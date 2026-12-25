use hub_protocol::{Circle, EditCircle, NewCircle};
use uuid::Uuid;

use crate::{Error, Session};

/// Some of the people at home, who can see what the others do not know of.
impl Session {
    /// Those that whoever is signed in belongs to.
    pub async fn circles(&self) -> Result<Vec<Circle>, Error> {
        self.get("/circles").await
    }

    /// The circle of exactly these people and whoever asks, or with a name a new one.
    pub async fn choose_people(&self, name: Option<String>, people: Vec<Uuid>) -> Result<Circle, Error> {
        self.post("/circles", &NewCircle { name, people }).await
    }

    pub async fn change_circle(&self, id: Uuid, name: String, people: Vec<Uuid>) -> Result<Circle, Error> {
        self.put(&format!("/circles/{id}"), &EditCircle { name, people }).await
    }
}
