use hub_protocol::{Chosen, Circle, DeletedCircle, EditCircle, NewCircle};
use reqwest::Method;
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
        self.post("/circles", &NewCircle { name, people, groups: Vec::new(), starts_chat: false }).await
    }

    /// The circle of everyone in these groups and of these people besides. For one group alone it is the group. Whoever
    /// comes into one of the groups later is in it, too.
    pub async fn choose(&self, chosen: Chosen) -> Result<Circle, Error> {
        let [groups, people] = [chosen.groups, chosen.people].map(|ids| ids.into_iter().collect());
        self.post("/circles", &NewCircle { name: None, people, groups, starts_chat: false }).await
    }

    /// A new group whose chat this device starts right after.
    pub async fn add_group(&self, name: String, people: Vec<Uuid>) -> Result<Circle, Error> {
        self.post("/circles", &NewCircle { name: Some(name), people, groups: Vec::new(), starts_chat: true }).await
    }

    /// Says that the new account of this person is really theirs, so that they see again what both of them were in.
    pub async fn vouch_for(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/circles/waiting/{person}"), |request| request).await.map(drop)
    }

    pub async fn change_circle(&self, id: Uuid, name: String, people: Vec<Uuid>) -> Result<Circle, Error> {
        self.put(&format!("/circles/{id}"), &EditCircle { name, people }).await
    }

    /// Hides a group and everything in it from everybody. It can be brought back for 30 days.
    pub async fn delete_circle(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/circles/{id}"), |request| request).await.map(drop)
    }

    /// The deleted groups that whoever is signed in can bring back.
    pub async fn deleted_circles(&self) -> Result<Vec<DeletedCircle>, Error> {
        self.get("/circles/deleted").await
    }

    pub async fn restore_circle(&self, id: Uuid) -> Result<Circle, Error> {
        self.post(&format!("/circles/{id}/restore"), &()).await
    }
}
