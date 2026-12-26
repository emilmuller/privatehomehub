//! For our own apps: which other apps are connected, what they may do, and letting new ones in.

use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use hub_protocol::{ProblemCode, apps::*, clean_name};
use hub_vault::NewConnection;
use hub_web::{ApiError, Body, Gate, Result, SignedIn};
use uuid::Uuid;

use crate::{Apps, authorize, client::destination};

/// What the routes work with.
#[derive(Clone, FromRef)]
struct RouterState {
    gate: Gate,
    apps: Apps,
}

pub fn router(gate: Gate, apps: Apps) -> Router {
    Router::new()
        .route("/apps", get(list).post(connect_with_password))
        .route("/apps/{id}", put(change).delete(disconnect))
        .route("/apps/request", post(look))
        .route("/apps/request/answer", post(answer))
        .with_state(RouterState { gate, apps })
}

impl Apps {
    /// Leaves out what does not exist.
    pub(crate) fn within_reach(&self, mut allowed: Allowed) -> Allowed {
        allowed.areas.retain(|id, access| match self.0.areas.iter().find(|area| area.id == id) {
            Some(area) => {
                if !area.can_write {
                    *access = Access::Read;
                }
                true
            }
            None => false,
        });
        allowed
    }

    /// What a person decided, as long as it makes sense.
    fn check(&self, allowed: Allowed) -> Result<Allowed> {
        if allowed.areas.is_empty() {
            return Err(ApiError::bad_request("Select at least one permission"));
        }
        if self.within_reach(allowed.clone()) != allowed {
            return Err(ApiError::bad_request("This hub can't allow that"));
        }
        Ok(allowed)
    }
}

async fn list(State(apps): State<Apps>, me: SignedIn) -> Result<Json<ConnectedApps>> {
    Ok(Json(ConnectedApps {
        apps: apps.0.vault.apps(me.user_id).await?,
        areas: apps.0.areas.iter().map(|area| area.info()).collect(),
        addresses: apps.0.door.addresses(),
    }))
}

async fn connect_with_password(
    State(apps): State<Apps>,
    me: SignedIn,
    Body(new): Body<NewAppPassword>,
) -> Result<(StatusCode, Json<AppPassword>)> {
    let (name, allowed) = (clean_name(&new.name)?, apps.check(new.allowed)?);
    let connection = NewConnection { user_id: me.user_id, name: &name, client_id: None, allowed: &allowed };
    let (app, password) = apps.0.vault.connect_with_password(connection).await?;
    Ok((StatusCode::CREATED, Json(AppPassword { app, username: me.username.clone(), password })))
}

async fn change(
    State(apps): State<Apps>,
    me: SignedIn,
    Path(id): Path<Uuid>,
    Body(allowed): Body<Allowed>,
) -> Result<Json<ConnectedApp>> {
    Ok(Json(apps.0.vault.change_app(me.user_id, id, &apps.check(allowed)?).await?))
}

async fn disconnect(State(apps): State<Apps>, me: SignedIn, Path(id): Path<Uuid>) -> Result<StatusCode> {
    apps.0.vault.disconnect_app(me.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn no_such_code() -> ApiError {
    ApiError::new(ProblemCode::NotFound, "This code is invalid or expired")
}

async fn look(State(apps): State<Apps>, _: SignedIn, Body(typed): Body<ConnectCode>) -> Result<Json<AppRequest>> {
    let found = apps.0.requests.look(&typed.code, |waiting| AppRequest {
        name: waiting.wish.name.clone(),
        website: waiting.wish.website.clone(),
        goes_to: destination(&waiting.wish.redirect_uri),
        wants: waiting.wish.wants.clone(),
        expires_at: waiting.expires_at,
    });
    found.map(Json).ok_or_else(no_such_code)
}

async fn answer(State(apps): State<Apps>, me: SignedIn, Body(answer): Body<AnswerApp>) -> Result<StatusCode> {
    let allowed = answer.allowed.map(|allowed| apps.check(allowed)).transpose()?;
    let known = apps
        .0
        .requests
        .answer(&answer.code, me.user_id, allowed, |wish, code| authorize::answer(wish, code.ok_or("access_denied")));
    if known { Ok(StatusCode::NO_CONTENT) } else { Err(no_such_code()) }
}
