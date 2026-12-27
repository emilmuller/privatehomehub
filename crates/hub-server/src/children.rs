//! Permissions of child accounts: whoever manages a child sets the rules and answers what it asks for, in the app or with
//! the buttons of a notice. The child sees all of it, too. The rules themselves are in `hub-vault`, and each part of the
//! hub asks there before a child does something, see [`hub_web::wish`].

use anyhow::Context;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use futures::future::BoxFuture;
use hub_agent::{Agents, Alerted, Carers, CarersSay, Danger, ForAChild};
use hub_home::Home;
use hub_messages::Messages;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    Person, ProblemCode,
    children::{
        AnswerChild, ChildAlert, ChildAnswer, ChildArea, ChildPermissions, ChildRequest, HOURS, Lasts, SetChildRule,
    },
    notices::{Does, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use hub_vault::{May, SentAlert, SignedInDevice, Vault, Wish};
use hub_web::{ApiError, SignedIn};
use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::app::App;

pub fn router() -> Router<App> {
    Router::new()
        .route("/people/{id}/permissions", get(permissions))
        .route("/people/{id}/permissions/{area}", put(set_rule))
        .route("/people/{id}/requests/{request}", post(answer).delete(withdraw))
}

/// The assistant reads what strangers write, and nobody may talk it into this.
fn in_person(me: SignedIn) -> Result<SignedIn, ApiError> {
    match me.is_assistant {
        true => Err(ApiError::new(ProblemCode::NotAllowed, "Permissions of a child can only be changed in the app")),
        false => Ok(me),
    }
}

/// For the child and whoever manages it.
async fn permissions(
    State(vault): State<Vault>,
    me: SignedIn,
    Path(person): Path<Uuid>,
) -> Result<Json<ChildPermissions>, ApiError> {
    let mut permissions = vault.child_permissions(person).await?;
    if person != me.person_id {
        if vault.decides_for(me.user_id, &[person]).await?.is_empty() {
            return Err(ApiError::not_found());
        }
        let alerts = vault.alerts_about_child(person).await?;
        let shown = |alert: SentAlert| ChildAlert { id: alert.id, text: why(&alert).into(), at: alert.sent_at };
        permissions.alerts = alerts.into_iter().map(shown).collect();
    }
    Ok(Json(permissions))
}

async fn set_rule(
    State(app): State<App>,
    me: SignedIn,
    Path((person, area)): Path<(Uuid, ChildArea)>,
    Json(set): Json<SetChildRule>,
) -> Result<StatusCode, ApiError> {
    let child = app.vault.set_child_rule(&in_person(me)?.device, person, area, set.rule).await?;
    app.permissions().changed(child).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn answer(
    State(app): State<App>,
    me: SignedIn,
    Path((person, request)): Path<(Uuid, Uuid)>,
    Json(answer): Json<AnswerChild>,
) -> Result<StatusCode, ApiError> {
    app.permissions().answer(&in_person(me)?.device, person, request, answer.is_allowed).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The child does not want it any more.
async fn withdraw(
    State(app): State<App>,
    me: SignedIn,
    Path((person, request)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let me = in_person(me)?;
    if person != me.person_id {
        return Err(ApiError::not_found());
    }
    app.vault.withdraw_child_request(me.user_id, request).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Asks for a child what the assistant can't do for it by itself.
pub struct ByVault(pub Vault);

impl Carers for ByVault {
    fn is_child(&self, user: Uuid) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move { Ok(self.0.is_child(user).await?) })
    }

    fn decides(&self, user: Uuid, area: ChildArea) -> BoxFuture<'_, anyhow::Result<bool>> {
        // Nobody has asked for anything without a name, so this is only about the rule.
        Box::pin(async move { Ok(self.0.may(user, area, "").await? == May::Yes) })
    }

    fn ask<'a>(&'a self, child: Uuid, wish: ForAChild<'a>) -> BoxFuture<'a, anyhow::Result<CarersSay>> {
        Box::pin(async move {
            let ForAChild { area, key, question, details } = wish;
            let what = format!("let the assistant do this: {}", question.trim_end_matches('?'));
            let wish = Wish { area, key, what: &what, details: details.trim_end(), lasts: Lasts::Once };
            Ok(match self.0.may_or_ask(child, wish).await? {
                May::Yes => CarersSay::Yes,
                May::No => CarersSay::No,
                May::Ask => CarersSay::Nothing,
            })
        })
    }

    fn alert(&self, child: Uuid, danger: Danger) -> BoxFuture<'_, anyhow::Result<Alerted>> {
        Box::pin(async move {
            let is_new = self.0.alert_about_child(child, danger.name()).await?;
            Ok(Alerted { text: about(danger).into(), is_new })
        })
    }

    fn is_over<'a>(&'a self, child: Uuid, area: ChildArea, key: &'a str) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move { Ok(self.0.wish_is_over(child, area, key).await?) })
    }
}

/// What parents hear about what a child asks for, and the child about the answers.
#[derive(Clone)]
pub struct Permissions {
    pub vault: Vault,
    pub home: Home,
    pub messages: Messages,
    pub agents: Agents,
}

impl App {
    pub fn permissions(&self) -> Permissions {
        Permissions {
            vault: self.vault.clone(),
            home: self.home.clone(),
            messages: self.messages.clone(),
            agents: self.agents.clone(),
        }
    }
}

/// What is on a button.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Pressing {
    Answer { person: Uuid, request: Uuid, is_allowed: bool },
    Withdraw { request: Uuid },
}

impl Pressing {
    fn on(self, label: &str) -> Press {
        Press { label: label.into(), does: Does::Touch(serde_json::to_value(self).unwrap_or_default()) }
    }
}

impl Permissions {
    async fn answer(
        &self,
        by: &SignedInDevice,
        person: Uuid,
        request: Uuid,
        is_allowed: bool,
    ) -> Result<(), hub_vault::VaultError> {
        let child = self.vault.answer_child(by, person, request, is_allowed).await?;
        self.changed(child).await;
        Ok(())
    }

    /// What waited for this goes on.
    pub async fn changed(&self, child: Uuid) {
        self.messages.permissions_changed(child).await;
        if let Err(error) = self.agents.permissions_changed(child).await {
            tracing::error!("The assistant of a child doesn't hear that its permissions changed: {error:#}");
        }
    }

    async fn notices(&self, asked: &Asked) -> anyhow::Result<Vec<Notice>> {
        let is_child = self.vault.is_child(asked.user).await?;
        let children = if is_child { vec![asked.person] } else { self.vault.children_of(asked.user).await? };
        if children.is_empty() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        for child in children {
            // The child has heard of an alert from the assistant.
            let alerts = if is_child { vec![] } else { self.vault.alerts_about_child(child).await? };
            found.push((child, alerts, self.vault.child_permissions(child).await?.requests));
        }
        if found.iter().all(|(_, alerts, requests)| alerts.is_empty() && requests.is_empty()) {
            return Ok(Vec::new());
        }
        let people = self.home.people().await?;
        let mut all = Vec::new();
        for (child, alerts, requests) in &found {
            all.extend(alerts.iter().map(|alert| alarm(*child, alert, &people)));
            all.extend(requests.iter().filter_map(|request| match (is_child, request.answer) {
                (true, None) => Some(waits(*child, request)),
                (true, Some(answer)) => answered(*child, request, answer, &people, asked),
                (false, None) => Some(asks(*child, request, &people)),
                (false, Some(_)) => None,
            }));
        }
        Ok(all)
    }

    async fn press(&self, asked: &Asked, with: &Value) -> anyhow::Result<Pressed> {
        let said = match Pressing::deserialize(with)? {
            Pressing::Answer { person, request, is_allowed } => {
                let by = self.vault.without_device(asked.user).await?.context("There is no such account")?;
                self.answer(&by, person, request, is_allowed).await?;
                if is_allowed { "Allowed" } else { "Not allowed" }
            }
            Pressing::Withdraw { request } => {
                self.vault.withdraw_child_request(asked.user, request).await?;
                self.changed(asked.user).await;
                "Request canceled"
            }
        };
        Ok(Pressed { said: Some(said.into()), back: None })
    }
}

/// The first name, as long as nobody else is called that.
fn name(people: &[Person], id: Option<Uuid>) -> &str {
    let Some(person) = people.iter().find(|person| Some(person.id) == id) else { return "Someone" };
    let first = |person: &Person| person.name.split_whitespace().next().map(str::to_lowercase);
    match people.iter().filter(|other| first(other) == first(person)).count() {
        1 => person.name.split_whitespace().next().unwrap_or(&person.name),
        _ => &person.name,
    }
}

/// What parents read when the assistant alerts them. It says why, and that they won't read what the child wrote.
fn about(danger: Danger) -> &'static str {
    match danger {
        Danger::SelfHarm => {
            "The assistant sent this alert because your child may be thinking about self-harm or suicide. Go to them or \
             call them now, listen calmly, and don't leave them alone. If you can't reach them, call the emergency \
             services. What your child wrote stays private."
        }
        Danger::Harmed => {
            "The assistant sent this alert because someone may be hurting or threatening your child. Go to them or call \
             them now, and listen calmly. What your child wrote stays private."
        }
        Danger::Stranger => {
            "The assistant sent this alert because someone from the internet may be trying to harm your child. Go to them \
             or call them now, and don't delete any messages. What your child wrote stays private."
        }
        Danger::Emergency => {
            "The assistant sent this alert because your child may need help right away, for example with an injury or \
             poisoning. Go to them or call them now. If you can't reach them, call the emergency services. What your child \
             wrote stays private."
        }
    }
}

fn why(alert: &SentAlert) -> &'static str {
    let danger = Danger::ALL.into_iter().find(|danger| danger.name() == alert.danger);
    about(danger.unwrap_or(Danger::Emergency))
}

/// For whoever manages the child, for a week or until they put it away. A brother or sister may be near the screen, so
/// only the page of the child says why.
fn alarm(child: Uuid, alert: &SentAlert, people: &[Person]) -> Notice {
    let name = name(people, Some(child));
    Notice {
        id: alert.id.to_string(),
        kind: "alert".into(),
        icon: "🆘".into(),
        title: format!("{name} needs your help now"),
        text: format!("The assistant sent this alert. You can read why on {name}'s page."),
        weight: Weight::Danger,
        ..of(child)
    }
}

/// For whoever manages the child.
fn asks(child: Uuid, request: &ChildRequest, people: &[Person]) -> Notice {
    let answer = |is_allowed| Pressing::Answer { person: child, request: request.id, is_allowed };
    Notice {
        // The child waits for it.
        weight: Weight::Urgent,
        presses: vec![answer(true).on(request.lasts.allow()), answer(false).on("Don't allow")],
        ..notice(child, request, format!("{} wants to {}", name(people, Some(child)), request.what))
    }
}

/// For the child, as long as nobody has answered.
fn waits(child: Uuid, request: &ChildRequest) -> Notice {
    Notice {
        presses: vec![Pressing::Withdraw { request: request.id }.on("Cancel request")],
        ..notice(child, request, format!("Waiting for permission to {}", request.what))
    }
}

/// For the child, for a day. Nothing about what it hasn't asked for.
fn answered(
    child: Uuid,
    request: &ChildRequest,
    answer: ChildAnswer,
    people: &[Person],
    asked: &Asked,
) -> Option<Notice> {
    let is_new = asked.now.duration_since(answer.at) < SignedDuration::from_hours(HOURS);
    if !is_new || answer.at <= request.at {
        return None;
    }
    let who = name(people, answer.by);
    let title = match answer.is_allowed {
        true => format!("{who} allowed you to {}", request.what),
        false => format!("{who} didn't allow you to {}", request.what),
    };
    let id = format!("{}-{}", request.id, answer.at.as_second());
    Some(Notice { id, weight: Weight::Urgent, ..notice(child, request, title) })
}

fn notice(child: Uuid, request: &ChildRequest, title: String) -> Notice {
    Notice {
        id: request.id.to_string(),
        kind: "permission".into(),
        icon: "✋".into(),
        title,
        text: request.details.replace('\n', " "),
        ..of(child)
    }
}

fn of(child: Uuid) -> Notice {
    Notice {
        id: String::new(),
        kind: String::new(),
        icon: String::new(),
        title: String::new(),
        text: String::new(),
        weight: Weight::Note,
        at: None,
        people: vec![child],
        // Home only counts what is private until somebody asks for it, and this has to be seen in time.
        private: false,
        about: None,
        opens: Some(Thing::new(ThingKind::Person, child)),
        presses: vec![],
    }
}

impl Lookout for Permissions {
    fn id(&self) -> &'static str {
        "permissions"
    }

    /// Neither for whoever has got to a browser of a parent, nor for the assistant.
    fn speaks_in_browsers(&self) -> bool {
        false
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.notices(asked).await.map_err(|error| error.to_string()) })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async { self.press(asked, with).await.map_err(|error| error.to_string()) })
    }
}
