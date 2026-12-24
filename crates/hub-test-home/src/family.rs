use std::{fs, path::Path};

use hub_client::{
    Error, Hub, Session, SignUp,
    protocol::{HubLink, Person},
};
use jiff::civil::{Date, date};

pub const PASSWORD: &str = "123";

/// Everybody in the test home. Those with a session have an account.
pub struct Family {
    /// Owns the hub.
    pub bob: Session,
    pub alice: Session,
    /// Their daughter.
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
            alice: invite(&hub, &bob, "alice", "Alice Berg").await?,
            emma: invite(&hub, &bob, "emma", "Emma Berg").await?,
            rose: invite(&hub, &bob, "rose", "Rose Hill").await?,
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
        Ok(family)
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

pub async fn invite(hub: &Hub, owner: &Session, username: &str, name: &str) -> anyhow::Result<Session> {
    let person = owner.add_person(name).await?;
    let link: HubLink = owner.invite(person.id).await?.link.parse()?;
    Ok(hub.sign_up(&link, form(username, name)).await?)
}

async fn set_birthday(owner: &Session, person: &Person, birthday: Date) -> Result<(), Error> {
    owner.set_birthday(person.id, Some(birthday)).await
}

pub fn form(username: &str, name: &str) -> SignUp {
    SignUp { username: username.into(), name: name.into(), password: PASSWORD.into(), hub_name: None }
}
