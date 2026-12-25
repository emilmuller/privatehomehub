use hub_protocol::about::Fact;
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// What is good to know about each person.
impl Session {
    /// What whoever is signed in may know about somebody.
    pub async fn facts(&self, person: Uuid) -> Result<Vec<Fact>, Error> {
        self.get(&format!("/facts?person={person}")).await
    }

    pub async fn fact(&self, id: Uuid) -> Result<Fact, Error> {
        self.get(&format!("/facts/{id}")).await
    }

    /// Adds a fact, or changes the one that has this id. That also brings back one that was deleted, and moves it to
    /// whoever may see it from now on.
    pub async fn save_fact(&self, fact: &Fact) -> Result<Fact, Error> {
        Ok(self.send(Method::PUT, &format!("/facts/{}", fact.id), |request| request.json(fact)).await?.json().await?)
    }

    pub async fn remove_fact(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/facts/{id}"), |request| request).await.map(drop)
    }
}
