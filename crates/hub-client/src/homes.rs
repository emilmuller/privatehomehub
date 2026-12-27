use hub_protocol::{Audience, homes::*};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

/// Homes that are connected with this one.
impl Session {
    /// Changes who at home sees each of these. Whatever does not work for some of them is still done for the others. Says
    /// with which it worked, and who saw them before.
    pub async fn show_all(
        &self,
        area: &str,
        items: Vec<(String, Audience)>,
        to: impl Fn(&str) -> Audience + Send,
    ) -> (Vec<(String, Audience)>, Option<Error>) {
        let (mut done, mut trouble) = (Vec::new(), None);
        for (item, was) in items {
            match self.show_to(area, &item, to(&item)).await {
                Ok(()) => done.push((item, was)),
                Err(error) => trouble = trouble.or(Some(error)),
            }
        }
        (done, trouble)
    }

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

    /// Which homes see something of this one, and what they could be allowed to do with it.
    pub async fn sharing(&self, area: &str, item: &str) -> Result<Sharing, Error> {
        self.get(&format!("/shares/{area}/{item}")).await
    }

    /// Lets these people at home see something from now on, and nobody else. Whatever is in it comes along.
    pub async fn show_to(&self, area: &str, item: &str, audience: Audience) -> Result<(), Error> {
        let path = format!("/shares/{area}/{item}/audience");
        self.send(Method::PUT, &path, |request| request.json(&ShowTo { audience })).await.map(drop)
    }

    /// Lets another home see something, or changes what it can do with it.
    pub async fn share_with_home(&self, area: &str, item: &str, home: Uuid, access: Access) -> Result<(), Error> {
        let path = format!("/shares/{area}/{item}/homes/{home}");
        self.send(Method::PUT, &path, |request| request.json(&ShareWith { access })).await.map(drop)
    }

    pub async fn unshare_with_home(&self, area: &str, item: &str, home: Uuid) -> Result<(), Error> {
        let path = format!("/shares/{area}/{item}/homes/{home}");
        self.send(Method::DELETE, &path, |request| request).await.map(drop)
    }

    /// Makes a link that opens something in any browser, or changes until when the one that is there works. Says what it is.
    pub async fn make_link(&self, area: &str, item: &str, link: &MakeLink) -> Result<String, Error> {
        let path = format!("/shares/{area}/{item}/link");
        let link: LinkAddress = read(self.send(Method::PUT, &path, |request| request.json(link)).await?).await?;
        Ok(link.address)
    }

    /// The link itself. Whoever has it can open the thing.
    pub async fn link_address(&self, area: &str, item: &str) -> Result<String, Error> {
        let link: LinkAddress = self.get(&format!("/shares/{area}/{item}/link")).await?;
        Ok(link.address)
    }

    pub async fn turn_off_link(&self, area: &str, item: &str) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/shares/{area}/{item}/link"), |request| request).await.map(drop)
    }

    /// Takes something that another home shares off the pages here, or shows it again.
    pub async fn hide_received(&self, id: Uuid, hidden: bool) -> Result<(), Error> {
        let method = if hidden { Method::DELETE } else { Method::PUT };
        self.send(method, &format!("/homes/received/{id}"), |request| request).await.map(drop)
    }

    /// The picture of somebody who lives in another home.
    pub async fn picture_elsewhere(&self, person: Uuid) -> Result<Vec<u8>, Error> {
        let answer = self.send(Method::GET, &format!("/homes/people/{person}/picture"), |request| request).await?;
        Ok(answer.bytes().await?.to_vec())
    }
}
