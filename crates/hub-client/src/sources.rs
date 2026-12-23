use hub_protocol::sources::{ChangeSource, NewSource, Source};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Other systems that whoever is signed in has connected. Follow the topic
    /// [`SOURCES`](hub_protocol::sources::SOURCES).
    pub async fn sources(&self) -> Result<Vec<Source>, Error> {
        self.get("/sources").await
    }

    /// Connects the hub to another system. Fails with words for people if that does not work.
    pub async fn add_source(&self, new: &NewSource) -> Result<Source, Error> {
        self.post("/sources", new).await
    }

    pub async fn change_source(&self, id: Uuid, change: &ChangeSource) -> Result<Source, Error> {
        self.post(&format!("/sources/{id}"), change).await
    }

    /// Looks for something new right away, and tries again what did not work.
    pub async fn look_now(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/sources/{id}/look"), |request| request).await.map(drop)
    }

    /// Ends the connection. What came from there stays.
    pub async fn remove_source(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/sources/{id}"), |request| request).await.map(drop)
    }
}
