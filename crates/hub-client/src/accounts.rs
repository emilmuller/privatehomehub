use hub_protocol::accounts::{
    ConnectedAccount, FinishSignIn, FoundService, NewAccount, OpenedAccount, Part, Places, Registration, Service,
    TurnOn,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

fn path(id: Uuid, part: Part) -> String {
    let part = serde_json::to_value(part).unwrap_or_default();
    format!("/accounts/{id}/parts/{}", part.as_str().unwrap_or_default())
}

/// The accounts that whoever is signed in has at other services. Nobody can ask for those of somebody else.
impl Session {
    /// The services that the hub knows, the best known first.
    pub async fn account_services(&self) -> Result<Vec<Service>, Error> {
        self.get("/accounts/services").await
    }

    /// Those where the hub can use an account for at least one of these.
    pub async fn account_services_for(&self, parts: &[Part]) -> Result<Vec<Service>, Error> {
        let mut services = self.account_services().await?;
        services.retain(|service| parts.iter().any(|part| service.parts.contains(part)));
        Ok(services)
    }

    /// Tells the hub under which name a service knows it. Only for administrators.
    pub async fn register_service(&self, service: &str, registration: &Registration) -> Result<(), Error> {
        let path = format!("/accounts/services/{service}");
        self.send(Method::PUT, &path, |request| request.json(registration)).await.map(drop)
    }

    /// Finds out where the account of an email address or another name is.
    pub async fn find_service(&self, username: &str) -> Result<FoundService, Error> {
        self.post("/accounts/find", &username).await
    }

    pub async fn accounts(&self) -> Result<Vec<ConnectedAccount>, Error> {
        self.get("/accounts").await
    }

    pub async fn account(&self, id: Uuid) -> Result<ConnectedAccount, Error> {
        self.get(&format!("/accounts/{id}")).await
    }

    /// Lets the hub into an account with a password, or again.
    pub async fn open_account(&self, new: &NewAccount) -> Result<OpenedAccount, Error> {
        self.post("/accounts", new).await
    }

    /// The same with the answer from a page, see [`PageSignIn`](crate::PageSignIn).
    pub async fn finish_sign_in(&self, answer: &FinishSignIn) -> Result<OpenedAccount, Error> {
        self.post("/accounts/finish", answer).await
    }

    /// Does something more with an account. `places` say where it is, if the hub cannot find out.
    pub async fn turn_on(&self, account: Uuid, part: Part, places: Places) -> Result<OpenedAccount, Error> {
        self.post(&path(account, part), &TurnOn { places }).await
    }

    /// What came from there disappears here, and nothing changes there. The hub forgets an account that is used for nothing.
    pub async fn turn_off(&self, account: Uuid, part: Part) -> Result<(), Error> {
        self.send(Method::DELETE, &path(account, part), |request| request).await.map(drop)
    }

    /// Forgets an account. What came from there disappears here, and nothing changes there.
    pub async fn remove_account_elsewhere(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/accounts/{id}"), |request| request).await.map(drop)
    }
}
