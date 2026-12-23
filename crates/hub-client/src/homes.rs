use hub_protocol::homes::*;
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// Homes that are connected with this one.
impl Session {
    pub async fn homes(&self) -> Result<Homes, Error> {
        self.get("/homes").await
    }

    /// Makes an invitation for another home. `find` are people who can be found from there once it accepts.
    pub async fn invite_home(&self, find: Vec<Uuid>) -> Result<HomeInvitation, Error> {
        self.post("/homes/invitations", &InviteHome { find }).await
    }

    pub async fn take_back_home_invitation(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/homes/invitations/{id}"), |request| request).await.map(drop)
    }

    /// Accepts the invitation of another home.
    pub async fn connect_home(&self, link: String, find: Vec<Uuid>) -> Result<OtherHome, Error> {
        self.post("/homes", &ConnectHome { link, find }).await
    }

    /// Ends the connection with a home, or forgets one that has ended it.
    pub async fn end_home(&self, home: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/homes/{home}"), |request| request).await.map(drop)
    }

    /// Lets somebody of this home be found from another one, or not any more.
    pub async fn let_find(&self, home: Uuid, person: Uuid, on: bool) -> Result<(), Error> {
        let find = LetFind { person, on };
        self.send(Method::PUT, &format!("/homes/{home}/found"), |request| request.json(&find)).await.map(drop)
    }

    /// Takes back something that another home may see.
    pub async fn stop_sharing_with_home(&self, home: Uuid, share: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/homes/{home}/shares/{share}"), |request| request).await.map(drop)
    }

    /// The picture of somebody who lives in another home.
    pub async fn picture_elsewhere(&self, person: Uuid) -> Result<Vec<u8>, Error> {
        let answer = self.send(Method::GET, &format!("/homes/people/{person}/picture"), |request| request).await?;
        Ok(answer.bytes().await?.to_vec())
    }
}
