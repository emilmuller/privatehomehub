use hub_protocol::apps::*;
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// Apps that somebody else made and that this user has connected.
impl Session {
    pub async fn connected_apps(&self) -> Result<ConnectedApps, Error> {
        self.get("/apps").await
    }

    /// Makes a password for one app. The hub shows it only this once.
    pub async fn connect_app(&self, name: &str, allowed: Allowed) -> Result<AppPassword, Error> {
        self.post("/apps", &NewAppPassword { name: name.into(), allowed }).await
    }

    pub async fn change_app(&self, id: Uuid, allowed: &Allowed) -> Result<ConnectedApp, Error> {
        self.put(&format!("/apps/{id}"), allowed).await
    }

    pub async fn disconnect_app(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/apps/{id}"), |request| request).await.map(drop)
    }

    /// The app that shows this code. Fails with [`ProblemCode::NotFound`](hub_protocol::ProblemCode::NotFound) if
    /// there is none, or not any more.
    pub async fn app_request(&self, code: &str) -> Result<AppRequest, Error> {
        self.post("/apps/request", &ConnectCode { code: code.into() }).await
    }

    /// Lets the app in, or turns it away when nothing is allowed.
    pub async fn answer_app(&self, code: &str, allowed: Option<Allowed>) -> Result<(), Error> {
        let answer = AnswerApp { code: code.into(), allowed };
        self.send(Method::POST, "/apps/request/answer", |request| request.json(&answer)).await.map(drop)
    }
}
