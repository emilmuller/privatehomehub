//! Getting back into an account: the recovery code that somebody keeps, and the contacts who can give them one. How it
//! stays closed to everybody else is described in [`hub_protocol::recovery`]. Signing in with a code is in [`crate::auth`].

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, post, put},
};
use hub_home::{Circles, Home};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    HubLink, Person, ProblemCode,
    notices::{ACCESS, Notice, Thing, ThingKind, Weight},
    recovery::{
        ChooseRecoveryContact, GiveRecoveryCode, NewRecoveryCode, Recovery, RecoveryCodeMade, RecoveryFrom,
        RecoveryRequest,
    },
};
use hub_vault::Vault;
use hub_web::{ApiError, Confirmed, SignedIn};
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    app::App,
    manage::{name_of, say, short},
};

pub fn router() -> Router<App> {
    Router::new()
        .route("/recovery", get(all))
        .route("/recovery/code", post(new_code))
        .route("/recovery/contacts/{person}", put(choose).delete(remove))
        .route("/recovery/for/{person}", post(give))
        .route("/recovery/requests/{id}", delete(deny))
}

/// The assistant reads what strangers write, and nobody may talk it into this.
fn in_person(me: SignedIn) -> Result<SignedIn, ApiError> {
    match me.is_assistant {
        true => Err(ApiError::new(ProblemCode::NotAllowed, "Account recovery can only be changed in the app")),
        false => Ok(me),
    }
}

async fn all(State(vault): State<Vault>, me: SignedIn) -> Result<Json<Recovery>, ApiError> {
    Ok(Json(vault.recovery(me.user_id).await?))
}

/// It does not need to be [`Confirmed`], because then somebody who forgot their password could never choose another one.
/// The code takes longer in that case.
async fn new_code(
    State(app): State<App>,
    me: SignedIn,
    Json(new): Json<NewRecoveryCode>,
) -> Result<Json<RecoveryCodeMade>, ApiError> {
    let opens_at = app.vault.make_recovery_code(&in_person(me)?.device, &new).await?;
    Ok(Json(made(&app, new.proof, opens_at).await))
}

/// The app adds the code to the link, because the hub does not know it.
async fn made(app: &App, proof: String, opens_at: Option<Timestamp>) -> RecoveryCodeMade {
    // They may be anywhere when they need it.
    let link = HubLink { place: app.away.place().await.map(short), ..app.about.link(proof) };
    RecoveryCodeMade { opens_at, link: link.to_string() }
}

async fn choose(
    State(app): State<App>,
    me: Confirmed,
    Path(person): Path<Uuid>,
    Json(chosen): Json<ChooseRecoveryContact>,
) -> Result<StatusCode, ApiError> {
    if let Some(contact) = app.vault.choose_recovery_contact(&me, person, &chosen).await? {
        let name = name_of(&app, &me).await?;
        let words = "If they lose access to their account, they can ask you for a recovery code. You can create it under \
                     “Settings”, “Sign-in and security”. You can't see anything that's private to them.";
        say(&app, contact, person, &format!("{name} chose you as a recovery contact"), words).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(vault): State<Vault>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    vault.remove_recovery_contact(in_person(me)?.user_id, person).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The person hears of it from [`Recoveries`].
async fn give(
    State(app): State<App>,
    me: SignedIn,
    Path(person): Path<Uuid>,
    Json(given): Json<GiveRecoveryCode>,
) -> Result<Json<RecoveryCodeMade>, ApiError> {
    let opens_at = app.vault.give_recovery_code(in_person(me)?.user_id, person, &given).await?;
    Ok(Json(made(&app, given.proof, opens_at).await))
}

async fn deny(State(vault): State<Vault>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode, ApiError> {
    vault.deny_recovery(in_person(me)?.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Tells somebody that there is a code for their account that they did not make themselves, for as long as it is so, and
/// that they have no way back in yet. Whoever has another account hears what that means, and so do those who shared
/// something with them before.
pub struct Recoveries {
    pub vault: Vault,
    pub home: Home,
    pub circles: Circles,
}

impl Recoveries {
    async fn notices(&self, asked: &Asked) -> anyhow::Result<Vec<Notice>> {
        let Recovery { requests, chosen_by, .. } = self.vault.recovery(asked.user).await?;
        let mut all = Vec::new();
        if !requests.is_empty() || chosen_by.iter().any(|one| one.given.is_some()) {
            let people = self.home.people().await?;
            all.extend(requests.iter().map(|one| requested(one, &people, asked)));
            let works = |given: &&RecoveryRequest| given.opens_at.is_none();
            all.extend(chosen_by.iter().filter_map(|one| {
                let given = one.given.as_ref().filter(works)?;
                let name = name(&people, one.person);
                let title = format!("The recovery code for {name} works now");
                let text = "They can use it to choose a new password.".into();
                Some(notice(format!("works-{}", given.id), title, text, Weight::Matters, vec![one.person]))
            }));
        }
        let mut waiting: Vec<Uuid> = self.circles.of(asked.person).into_iter().flat_map(|one| one.waiting).collect();
        // A child cannot confirm it.
        if !waiting.is_empty() && !self.vault.is_child(asked.user).await? {
            waiting.sort();
            waiting.dedup();
            let (accounts, people) = (self.vault.owners().await?, self.home.people().await?);
            waiting.retain(|person| accounts.iter().any(|(_, one)| one == person));
            all.extend(waiting.into_iter().map(|person| has_new_account(person, name(&people, person))));
        }
        // It says the same to everybody, or whoever got in with somebody else's name would learn that there are groups.
        if self.vault.owners_of_removed().await?.iter().any(|(_, person)| *person == asked.person) {
            let title = "You have a new account".into();
            let text =
                "If you were in a group, you see it again once someone else in it confirms that it's you.".into();
            let opens = Some(Thing::new(ThingKind::Person, asked.person));
            let notice = notice("new-account".into(), title, text, Weight::Note, vec![]);
            all.push(Notice { opens, kind: "recovery".into(), icon: "👤".into(), ..notice });
        }
        if self.vault.has_no_way_back(asked.user).await? {
            let title = "Create a recovery code".into();
            let text = "Without one, nobody can open your private data if you forget your password.".into();
            let opens = Some(Thing::new(ThingKind::SetUp, "recovery"));
            let notice = notice("no-way-back".into(), title, text, Weight::Note, vec![]);
            all.push(Notice { opens, kind: "recovery".into(), icon: "🛟".into(), ..notice });
        }
        Ok(all)
    }
}

fn name(people: &[Person], who: Uuid) -> &str {
    people.iter().find(|person| person.id == who).map_or("someone", |person| &person.name)
}

/// It comes back every day, also when somebody has dismissed it, because that may have been somebody else at an open
/// computer. It has no button to deny it, because the assistant may press buttons, and only the person can say that they
/// are fine.
fn requested(one: &RecoveryRequest, people: &[Person], asked: &Asked) -> Notice {
    let (title, person) = match &one.from {
        RecoveryFrom::Contact { person } => {
            (format!("{} created a recovery code for your account", name(people, *person)), Some(*person))
        }
        RecoveryFrom::Device { name } => (format!("A recovery code was created on “{name}”"), None),
        RecoveryFrom::Hub => ("A recovery code for your account was created on the hub's computer".into(), None),
        RecoveryFrom::Unknown => ("Someone created a recovery code for your account".into(), None),
    };
    let text = match one.opens_at {
        Some(at) => {
            let day = at.to_zoned_datetime(asked.zone.clone()).strftime("%-d %B");
            format!("It works from {day}, and then opens your account. If you don't need it, deny it.")
        }
        None => "It works now and opens your account. If you don't need it, deny it.".into(),
    };
    // It is news again once it works.
    let state = if one.opens_at.is_some() { "waits" } else { "opens" };
    let id = format!("{state}-{}@{}", one.id, asked.today());
    notice(id, title, text, Weight::Urgent, person.into_iter().collect())
}

/// Only somebody who knows them can tell whether it is them, see [`Circles::vouch`].
fn has_new_account(person: Uuid, name: &str) -> Notice {
    let title = format!("{name} has a new account");
    let text = format!(
        "Check with {name} in person or on a call, then confirm it. Until then, {name} can't see what you shared with them."
    );
    let notice = notice(format!("new-account-{person}"), title, text, Weight::Matters, vec![person]);
    Notice { opens: Some(Thing::new(ThingKind::Person, person)), icon: "👤".into(), ..notice }
}

/// Home only counts what is private until somebody asks for it, and this has to be seen in time.
fn notice(id: String, title: String, text: String, weight: Weight, people: Vec<Uuid>) -> Notice {
    Notice {
        id,
        kind: ACCESS.into(),
        icon: "🔑".into(),
        title,
        text,
        weight,
        at: None,
        people,
        private: false,
        about: None,
        opens: Some(Thing::new(ThingKind::EmergencyAccess, "")),
        presses: vec![],
    }
}

impl Lookout for Recoveries {
    fn id(&self) -> &'static str {
        "recovery"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.notices(asked).await.map_err(|error| error.to_string()) })
    }
}
