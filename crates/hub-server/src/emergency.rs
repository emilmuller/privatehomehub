//! Emergency access: a contact whom somebody has chosen can request a copy of what is private to them, and gets it unless
//! they deny it in time. The gate in `hub-web` lets the contact read from then on, and only what goes into the copy.

use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_home::Home;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Person, ProblemCode,
    emergency::{ChooseContact, EmergencyAccess, EmergencyContact, EmergencyState},
    notices::{ACCESS, Notice, Thing, ThingKind, Weight},
};
use hub_vault::Vault;
use hub_web::{ApiError, Confirmed, SignedIn};
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

use crate::app::App;

const HOUR: Duration = Duration::from_secs(60 * 60);

pub fn router() -> Router<App> {
    Router::new()
        .route("/emergency-access", get(all))
        .route("/emergency-access/contacts/{person}", put(choose).delete(remove))
        .route("/emergency-access/contacts/{person}/deny", post(deny))
        .route("/emergency-access/to/{person}", post(request).delete(cancel))
}

/// The assistant reads what strangers write, and nobody may talk it into this.
fn in_person(me: SignedIn) -> Result<SignedIn, ApiError> {
    match me.is_assistant {
        true => Err(ApiError::new(ProblemCode::NotAllowed, "Emergency access can only be changed in the app")),
        false => Ok(me),
    }
}

async fn all(State(vault): State<Vault>, me: SignedIn) -> Result<Json<EmergencyAccess>, ApiError> {
    Ok(Json(vault.emergency_access(me.user_id).await?))
}

async fn choose(
    State(vault): State<Vault>,
    me: Confirmed,
    Path(person): Path<Uuid>,
    Json(chosen): Json<ChooseContact>,
) -> Result<StatusCode, ApiError> {
    vault.choose_emergency_contact(&me, person, chosen.days).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(vault): State<Vault>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    vault.remove_emergency_contact(in_person(me)?.user_id, person).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn deny(State(vault): State<Vault>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    vault.deny_emergency_access(in_person(me)?.user_id, person).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn request(State(vault): State<Vault>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    vault.request_emergency_access(in_person(me)?.user_id, person).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel(State(vault): State<Vault>, me: SignedIn, Path(person): Path<Uuid>) -> Result<StatusCode, ApiError> {
    vault.cancel_emergency_access(in_person(me)?.user_id, person).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Counts the hours in which the hub is on, for emergency access and for recovery codes that have to wait.
pub async fn count_hours(vault: Vault) {
    let mut hours = tokio::time::interval(HOUR);
    // A computer that slept does not catch up on them.
    hours.set_missed_tick_behavior(MissedTickBehavior::Delay);
    hours.tick().await;
    loop {
        hours.tick().await;
        if let Err(error) = vault.count_emergency_hour().await {
            tracing::error!("Nobody's emergency access came an hour closer: {error}");
        }
        if let Err(error) = vault.count_recovery_hour().await {
            tracing::error!("Nobody's recovery code came an hour closer: {error}");
        }
    }
}

/// Tells somebody that a contact wants access, for as long as it is so, and a contact that they have it.
pub struct EmergencyRequests {
    pub vault: Vault,
    pub home: Home,
}

impl EmergencyRequests {
    async fn notices(&self, asked: &Asked) -> anyhow::Result<Vec<Notice>> {
        let EmergencyAccess { contacts, chosen_by } = self.vault.emergency_access(asked.user).await?;
        let people = match contacts.iter().chain(&chosen_by).any(|one| one.state != EmergencyState::Off) {
            true => self.home.people().await?,
            false => return Ok(Vec::new()),
        };
        let requested = contacts.iter().filter_map(|one| requested(one, name(&people, one), asked));
        let open = chosen_by.iter().filter(|one| one.state == EmergencyState::Open);
        Ok(requested.chain(open.map(|one| can_export(one, name(&people, one)))).collect())
    }
}

fn name<'a>(people: &'a [Person], one: &EmergencyContact) -> &'a str {
    people.iter().find(|person| person.id == one.person).map_or("Someone", |person| &person.name)
}

/// For whoever the things belong to. A request comes back every day, also when they have dismissed it. It has no button to
/// deny it, because the assistant may press buttons, and only the person can say that they are fine.
fn requested(one: &EmergencyContact, name: &str, asked: &Asked) -> Option<Notice> {
    let what = "They can export your private files, photos, calendars, contacts and wiki";
    let notice = match one.state {
        EmergencyState::Off => return None,
        EmergencyState::Requested { opens_at } => {
            let day = opens_at.to_zoned_datetime(asked.zone.clone()).strftime("%-d %B");
            let (id, title) =
                (format!("{}@{}", one.person, asked.today()), format!("{name} requested emergency access"));
            notice(id, title, format!("{what} on {day} if you don't deny it."), Weight::Urgent, one.person)
        }
        EmergencyState::Open => {
            // It is news again with every copy.
            let (id, title, text) = match one.exported_at {
                Some(at) => {
                    let day = at.to_zoned_datetime(asked.zone.clone()).strftime("%-d %B");
                    let text =
                        format!("They made a copy on {day}, and can do so again until you end their emergency access.");
                    (format!("exported-{}@{day}", one.person), format!("{name} exported your private data"), text)
                }
                None => (format!("has-{}", one.person), format!("{name} has emergency access"), format!("{what}.")),
            };
            notice(id, title, text, Weight::Matters, one.person)
        }
    };
    // Home only counts what is private until somebody asks for it, and this has to be seen in time.
    Some(Notice { private: false, ..notice })
}

/// For the contact, once.
fn can_export(one: &EmergencyContact, name: &str) -> Notice {
    let text = "You can export their private files, photos, calendars, contacts and wiki.".into();
    let title = format!("You have emergency access to {name}");
    notice(format!("open-{}", one.person), title, text, Weight::Urgent, one.person)
}

fn notice(id: String, title: String, text: String, weight: Weight, person: Uuid) -> Notice {
    Notice {
        id,
        kind: ACCESS.into(),
        icon: "🔑".into(),
        title,
        text,
        weight,
        at: None,
        people: vec![person],
        private: true,
        about: None,
        opens: Some(Thing::new(ThingKind::EmergencyAccess, "")),
        presses: vec![],
    }
}

impl Lookout for EmergencyRequests {
    fn id(&self) -> &'static str {
        "emergency"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.notices(asked).await.map_err(|error| error.to_string()) })
    }
}
