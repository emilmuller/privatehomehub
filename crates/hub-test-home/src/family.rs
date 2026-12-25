use std::{fs, net::SocketAddr, path::Path};

use anyhow::Context;

use hub_client::{
    Error, Hub, SavedSession, Session, SignUp,
    protocol::{HubLink, Person, Role},
};
use jiff::civil::{Date, date};

pub const PASSWORD: &str = "123";

/// Everybody in the test home. Those with a session have an account.
pub struct Family {
    /// Owns the hub.
    pub bob: Session,
    /// Takes care of it as well.
    pub alice: Session,
    /// Their daughter. They manage her account.
    pub emma: Session,
    /// Their son, who is too young for an account.
    pub leo: Person,
    /// Alice's mother.
    pub rose: Session,
}

impl Family {
    pub async fn move_in(link: &HubLink) -> anyhow::Result<Self> {
        let hub = Hub::from_link(link).await?;
        let form = SignUp { hub_name: Some("The Bergs".into()), ..form("bob", "Bob Berg") };
        let bob = hub.sign_up(link, form).await?;
        let family = Self {
            alice: invite(&hub, &bob, "alice", "Alice Berg", false).await?,
            emma: invite(&hub, &bob, "emma", "Emma Berg", true).await?,
            rose: invite(&hub, &bob, "rose", "Rose Hill", false).await?,
            leo: bob.add_person("Leo Berg").await?,
            bob,
        };
        for (session, birthday) in [
            (&family.bob, date(1986, 3, 14)),
            (&family.alice, date(1988, 8, 2)),
            (&family.emma, date(2012, 1, 9)),
            (&family.rose, date(1957, 11, 23)),
        ] {
            set_birthday(&family.bob, &session.me().await?.person, birthday).await?;
        }
        set_birthday(&family.bob, &family.leo, date(2018, 5, 30)).await?;
        // Somebody has to take him where he has to be. Rose is only asked when they both cannot.
        let parents = [family.bob.me().await?.person.id, family.alice.me().await?.person.id];
        family.bob.look_after(family.leo.id, parents.into()).await?;
        family.bob.look_after(family.emma.me().await?.person.id, parents.into()).await?;
        family.bob.change_role(parents[1], Role::Administrator).await?;
        Ok(family)
    }

    /// The same people in a home where they live already.
    pub async fn come_home(hub: SocketAddr) -> anyhow::Result<Self> {
        let bob = sign_in(hub, "bob").await?;
        let leo = bob.people().await?.into_iter().map(|one| one.person).find(|person| person.name == "Leo Berg");
        Ok(Self {
            alice: sign_in(hub, "alice").await?,
            emma: sign_in(hub, "emma").await?,
            rose: sign_in(hub, "rose").await?,
            leo: leo.context("Leo does not live here any more")?,
            bob,
        })
    }

    /// Everybody but Bob has a picture, so that whoever tries things out as Bob can choose one.
    pub async fn choose_pictures(&self, samples: &Path) -> anyhow::Result<()> {
        for (session, picture) in
            [(&self.alice, "IMG_4238.jpg"), (&self.emma, "IMG_4233.jpg"), (&self.rose, "IMG_4258.jpg")]
        {
            session.choose_picture(session.me().await?.person.id, fs::read(samples.join(picture))?).await?;
        }
        self.bob.choose_picture(self.leo.id, fs::read(samples.join("IMG_4252.jpg"))?).await?;
        Ok(())
    }

    /// Signs everybody out again. Otherwise they would find a device among theirs that they never used.
    pub async fn leave(self) -> Result<(), Error> {
        for session in [self.bob, self.alice, self.emma, self.rose] {
            session.sign_out().await?;
        }
        Ok(())
    }
}

pub async fn sign_in(hub: SocketAddr, username: &str) -> anyhow::Result<Session> {
    let hub = Hub::find(&format!("127.0.0.1:{}", hub.port())).await?;
    hub.sign_in(username, PASSWORD).await.with_context(|| format!("{username} cannot sign in"))
}

/// With a device that the hub knows already.
pub async fn sign_in_again(hub: SocketAddr, saved: &SavedSession) -> anyhow::Result<Session> {
    let hub = Hub::find(&format!("127.0.0.1:{}", hub.port())).await?;
    hub.sign_in_again(saved, PASSWORD).await.with_context(|| format!("{} cannot sign in again", saved.username()))
}

pub async fn invite(
    hub: &Hub,
    owner: &Session,
    username: &str,
    name: &str,
    is_child: bool,
) -> anyhow::Result<Session> {
    let person = owner.add_person(name).await?;
    let link: HubLink = owner.invite(person.id, is_child).await?.link.parse()?;
    Ok(hub.sign_up(&link, form(username, name)).await?)
}

async fn set_birthday(owner: &Session, person: &Person, birthday: Date) -> Result<(), Error> {
    owner.set_birthday(person.id, Some(birthday)).await
}

pub fn form(username: &str, name: &str) -> SignUp {
    SignUp { username: username.into(), name: name.into(), password: PASSWORD.into(), hub_name: None }
}
