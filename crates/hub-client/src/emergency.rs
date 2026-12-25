use hub_protocol::emergency::{ChooseContact, EmergencyAccess};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Who can get a copy of what is private to this person in an emergency, and whose things they can get themselves.
    pub async fn emergency_access(&self) -> Result<EmergencyAccess, Error> {
        self.get("/emergency-access").await
    }

    /// Trusts somebody from now on. They have to request access, and get it after so many days.
    pub async fn choose_emergency_contact(&self, person: Uuid, days: u16) -> Result<(), Error> {
        let path = format!("/emergency-access/contacts/{person}");
        self.send(Method::PUT, &path, |request| request.json(&ChooseContact { days })).await.map(drop)
    }

    pub async fn remove_emergency_contact(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/emergency-access/contacts/{person}"), |request| request).await.map(drop)
    }

    /// Ends what a contact has requested, or already has.
    pub async fn deny_emergency_access(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/emergency-access/contacts/{person}/deny"), |request| request).await.map(drop)
    }

    /// Asks for access to what is private to `person`. They hear of it.
    pub async fn request_emergency_access(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/emergency-access/to/{person}"), |request| request).await.map(drop)
    }

    pub async fn cancel_emergency_access(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/emergency-access/to/{person}"), |request| request).await.map(drop)
    }
}
