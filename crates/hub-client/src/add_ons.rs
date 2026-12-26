use hub_protocol::{
    Audience,
    add_ons::{
        AddAddOn, AddOns, Added, DismissHomeRequest, HomeRequests, Review, SendAddOn, SendHomeRequest, Sendable, Trial,
    },
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// Pages that homes send each other as a copy, see [`hub_protocol::add_ons`].
impl Session {
    pub async fn add_ons(&self) -> Result<AddOns, Error> {
        self.get("/add-ons").await
    }

    /// What a home would get. Nothing is sent.
    pub async fn sendable_add_on(&self, screen: Uuid) -> Result<Sendable, Error> {
        self.get(&format!("/add-ons/send/{screen}")).await
    }

    pub async fn send_add_on(&self, this: &SendAddOn) -> Result<(), Error> {
        self.send(Method::POST, "/add-ons/send", |request| request.json(this)).await.map(drop)
    }

    /// One that has arrived, with everything there is to know before somebody adds it.
    pub async fn review_add_on(&self, id: Uuid) -> Result<Review, Error> {
        self.get(&format!("/add-ons/{id}")).await
    }

    /// Lets this person try it in a copy of what these people have.
    pub async fn try_add_on(&self, id: Uuid, audience: Audience) -> Result<Trial, Error> {
        self.post(&format!("/add-ons/{id}/try"), &AddAddOn { audience }).await
    }

    pub async fn end_add_on_trial(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/add-ons/{id}/try"), |request| request).await.map(drop)
    }

    pub async fn add_add_on(&self, id: Uuid, audience: Audience) -> Result<Added, Error> {
        self.post(&format!("/add-ons/{id}/add"), &AddAddOn { audience }).await
    }

    /// What other homes would like to have, and what is needed to send them a request of this one.
    pub async fn home_requests(&self) -> Result<HomeRequests, Error> {
        self.get("/add-ons/requests").await
    }

    pub async fn send_home_request(&self, this: &SendHomeRequest) -> Result<(), Error> {
        self.send(Method::POST, "/add-ons/requests", |request| request.json(this)).await.map(drop)
    }

    pub async fn dismiss_home_request(&self, id: Uuid, is_dismissed: bool) -> Result<(), Error> {
        let this = DismissHomeRequest { is_dismissed };
        self.send(Method::PUT, &format!("/add-ons/requests/{id}"), |request| request.json(&this)).await.map(drop)
    }

    pub async fn decline_add_on(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/add-ons/{id}"), |request| request).await.map(drop)
    }
}
