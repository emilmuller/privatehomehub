//! Some of the people at home, who can see things that the others do not know of. People call it a group.
//!
//! Its chat is made of messages that the hub cannot read, so the hub cannot start it or let anybody in. The apps of those in
//! the group do that, see `hub_messenger`.

use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_home::{Home, PrivateHomes};
use hub_protocol::{Chosen, Circle, DeletedCircle, EditCircle, NewCircle, ProblemCode};
use hub_web::{ApiError, SignedIn};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{app::App, erase};

pub fn router() -> Router<App> {
    Router::new()
        .route("/circles", get(circles).post(choose))
        .route("/circles/deleted", get(deleted))
        .route("/circles/{id}", put(change).delete(delete))
        .route("/circles/{id}/restore", post(restore))
        .route("/circles/waiting/{person}", post(vouch))
}

/// Only those that whoever asks is in.
async fn circles(State(private): State<PrivateHomes>, me: SignedIn) -> Json<Vec<Circle>> {
    Json(private.circles().of(me.person_id))
}

async fn choose(
    State(app): State<App>,
    me: SignedIn,
    Json(new): Json<NewCircle>,
) -> Result<(StatusCode, Json<Circle>), ApiError> {
    live_here(&app.home, &new.people).await?;
    let circles = app.private_homes.circles();
    let circle = match &new.name {
        Some(_) if !new.groups.is_empty() => return Err(ApiError::refused("A group can only have people in it")),
        Some(name) => circles.add(me.person_id, name, new.people, new.starts_chat).await?,
        None => {
            let [groups, people] = [new.groups, new.people].map(|ids| ids.into_iter().collect());
            circles.with(me.person_id, &Chosen { groups, people }).await?
        }
    };
    make_ready(app.private_homes.clone(), circle.id);
    let others = circle.people.iter().copied().filter(|person| *person != me.person_id).collect();
    welcome(&app, &me, &circle, others);
    Ok((StatusCode::CREATED, Json(circle)))
}

/// Gives it another name or other people. Whoever comes in sees everything in it. Somebody who waits because of a new account
/// comes in like this too, so it is the same as [`vouch`].
async fn change(
    State(app): State<App>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Json(edit): Json<EditCircle>,
) -> Result<Json<Circle>, ApiError> {
    live_here(&app.home, &edit.people).await?;
    let circles = app.private_homes.circles();
    let (before, waiting) =
        circles.for_person(id, me.person_id).map(|circle| (circle.people, circle.waiting)).unwrap_or_default();
    for person in waiting.iter().filter(|person| edit.people.contains(person)) {
        // Without an account they wait again once they have one.
        if app.vault.account_of(*person).await?.is_some() {
            may_vouch(&app, &me).await?;
        }
    }
    let circle = circles.change(me.person_id, id, &edit.name, edit.people).await?;
    let new = circle.people.iter().copied().filter(|person| !before.contains(person)).collect();
    welcome(&app, &me, &circle, new);
    Ok(Json(circle))
}

/// Hides it from everybody. Those who were in it can bring it back for a while.
async fn delete(State(app): State<App>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    let DeletedCircle { circle, .. } = app.private_homes.circles().delete(me.person_id, id).await?;
    let others = circle.people.iter().copied().filter(|person| *person != me.person_id).collect();
    let name = circle.name.unwrap_or_default();
    let words = "Its files, photos, events and chat are deleted after 30 days. Until then, you can restore it in People \
                 under “Groups”.";
    tell(&app, &me, others, move |who| format!("{who} deleted the group “{name}”"), words);
    Ok(StatusCode::NO_CONTENT)
}

/// The deleted ones that whoever asks can bring back.
async fn deleted(State(private): State<PrivateHomes>, me: SignedIn) -> Json<Vec<DeletedCircle>> {
    Json(private.circles().deleted_of(me.person_id))
}

async fn restore(
    State(private): State<PrivateHomes>,
    me: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<Circle>, ApiError> {
    let circle = private.circles().restore(me.person_id, id).await?;
    make_ready(private, id);
    Ok(Json(circle))
}

/// Whoever asks has made sure that the new account of this person is really theirs. The person is in everything again that
/// both of them were in.
async fn vouch(State(app): State<App>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    may_vouch(&app, &me).await?;
    app.vault.account_of(person).await?.ok_or_else(ApiError::not_found)?;
    match app.private_homes.circles().vouch(me.person_id, person).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found()),
    }
}

/// An administrator could try to get into a group with an account that they made for somebody in it. So whoever says that it is
/// really that person has to be an adult: a child is easier to fool or to push. And the assistant reads what strangers write,
/// so nobody may talk it into this.
async fn may_vouch(app: &App, me: &SignedIn) -> Result<(), ApiError> {
    if me.is_assistant {
        return Err(ApiError::new(ProblemCode::NotAllowed, "Only you can confirm that in the app"));
    }
    if app.vault.is_child(me.user_id).await? {
        return Err(ApiError::new(ProblemCode::NotAllowed, "An adult in the group has to confirm the new account"));
    }
    Ok(())
}

/// It takes a moment to open its database, so that is done by the time somebody puts something in.
fn make_ready(private: PrivateHomes, id: Uuid) {
    tokio::spawn(async move {
        if let Err(error) = private.open(id).await {
            tracing::error!("The database of a group could not be made: {error}");
        }
    });
}

/// Tells people that they are in a group now. Whoever is only chosen for one thing sees the thing.
fn welcome(app: &App, me: &SignedIn, circle: &Circle, new: Vec<Uuid>) {
    let Some(name) = circle.name.clone() else { return };
    let words = "You can see everything that is shared with the group.";
    tell(app, me, new, move |who| format!("{who} added you to the group “{name}”"), words);
}

/// Nobody waits for it. Those without an account do not hear of it.
fn tell(
    app: &App,
    me: &SignedIn,
    people: Vec<Uuid>,
    title: impl FnOnce(&str) -> String + Send + 'static,
    words: &'static str,
) {
    if people.is_empty() {
        return;
    }
    let (app, by, username) = (app.clone(), me.person_id, me.username.clone());
    tokio::spawn(async move {
        let known = app.home.person(by).await.ok().flatten();
        let title = title(&known.map_or(username, |person| person.name));
        for (user, person) in app.vault.owners().await.unwrap_or_default() {
            if people.contains(&person)
                && let Err(error) = app.agents.tell(user, person, &title, words).await
            {
                tracing::warn!("Somebody was not told about a group: {error:#}");
            }
        }
    });
}

async fn live_here(home: &Home, people: &[Uuid]) -> Result<(), ApiError> {
    let known = home.people().await?;
    match people.iter().all(|id| known.iter().any(|person| person.id == *id)) {
        true => Ok(()),
        false => Err(ApiError::refused("Select people from this home")),
    }
}

/// Deletes the groups for good that nobody wanted back.
pub async fn sweep(app: App) {
    let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        hours.tick().await;
        for id in app.private_homes.circles().expired(Timestamp::now()) {
            if let Err(error) = erase::group(&app, id).await {
                tracing::error!("A deleted group could not be thrown away: {error:#}");
            }
        }
    }
}
