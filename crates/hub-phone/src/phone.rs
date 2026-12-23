//! Finding a hub, coming in, and who uses this phone.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use futures::StreamExt;
use hub_client::{
    Hub as FoundHub, KnownHub, SavedSession, Session, Sighting, SignUp, call_this_device, look_around_with, nearby,
    protocol::{HubLink, LinkPurpose, Me},
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::{Home, Result, Trouble, Watch, kept, running::run};

/// Where the phone keeps secrets: the Keychain of iPhone, or the Keystore of Android.
#[uniffi::export(with_foreign)]
pub trait Keychain: Send + Sync {
    fn read(&self, name: String) -> Option<Vec<u8>>;
    /// False if it could not be kept.
    fn write(&self, name: String, secret: Vec<u8>) -> bool;
    fn delete(&self, name: String);
}

/// How the phone itself looks for things on the network. It only lets apps do that its own way.
#[uniffi::export(with_foreign)]
pub trait Surroundings: Send + Sync {
    /// Starts to look for services of the type `_privatehomehub._tcp`. Everything goes to `ear`, until [`stop`].
    ///
    /// [`stop`]: Surroundings::stop
    fn look(&self, ear: Arc<Ear>);
    fn stop(&self, ear: Arc<Ear>);
}

/// Hears of hubs on the network.
#[derive(uniffi::Object)]
pub struct Ear(mpsc::UnboundedSender<Sighting>);

#[uniffi::export]
impl Ear {
    /// `key` is what the service says about itself under that name.
    pub fn hear(&self, key: String, addresses: Vec<String>, port: u16) {
        // Addresses of IPv6 need to say which network they are on, and every hub has one of IPv4 at home.
        let addresses = addresses.into_iter().filter(|address| !address.contains(':'));
        if let Some(sighting) = Sighting::new(&key, addresses, port) {
            let _ = self.0.send(sighting);
        }
    }
}

struct Looking {
    surroundings: Arc<dyn Surroundings>,
    ear: Arc<Ear>,
}

impl Drop for Looking {
    fn drop(&mut self) {
        self.surroundings.stop(self.ear.clone());
    }
}

/// Somebody who uses this phone.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Person {
    /// Hand it back to say who is meant.
    pub id: String,
    pub username: String,
    pub name: String,
    pub hub_name: String,
    /// Whether they get in without their password.
    pub is_in: bool,
}

/// The same as it is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Resident {
    hub: KnownHub,
    me: Me,
    /// Nobody is let in without their password after signing out, even if the phone could not delete the secret.
    is_in: bool,
}

impl Resident {
    fn id(&self) -> String {
        format!("{}/{}", self.hub.key, self.me.username)
    }

    fn person(&self) -> Person {
        Person {
            id: self.id(),
            username: self.me.username.clone(),
            name: self.me.person.name.clone(),
            hub_name: self.hub.name.clone(),
            is_in: self.is_in,
        }
    }
}

/// This phone, whoever uses it.
#[derive(uniffi::Object)]
pub struct Phone {
    folder: PathBuf,
    keychain: Arc<dyn Keychain>,
    residents: Mutex<Vec<Resident>>,
}

#[uniffi::export]
impl Phone {
    /// `folder` is one that only this app can read. `name` is what people call this phone.
    #[uniffi::constructor]
    pub fn new(
        folder: String,
        name: String,
        keychain: Arc<dyn Keychain>,
        surroundings: Option<Arc<dyn Surroundings>>,
    ) -> Arc<Self> {
        call_this_device(&name);
        if let Some(surroundings) = surroundings {
            look_around_with(move || {
                let (sender, sightings) = mpsc::unbounded_channel();
                let looking = Looking { surroundings: surroundings.clone(), ear: Arc::new(Ear(sender)) };
                looking.surroundings.look(looking.ear.clone());
                let next = async |(mut sightings, looking): (mpsc::UnboundedReceiver<_>, _)| {
                    let sighting = sightings.recv().await?;
                    Some((sighting, (sightings, looking)))
                };
                futures::stream::unfold((sightings, looking), next).boxed()
            });
        }
        let folder = PathBuf::from(folder);
        let residents = kept::read(&folder.join("people.json")).unwrap_or_default();
        Arc::new(Self { folder, keychain, residents: Mutex::new(residents) })
    }

    /// Everybody who came in on this phone before, the last one first.
    pub fn people(&self) -> Vec<Person> {
        self.residents.lock().unwrap_or_else(PoisonError::into_inner).iter().map(Resident::person).collect()
    }

    /// Lets somebody in who has not signed out. Works without the hub.
    pub async fn enter(&self, id: String) -> Result<Arc<Home>> {
        let resident = self.resident(&id).filter(|resident| resident.is_in).ok_or(Trouble::SignedOut)?;
        let saved = self.saved(&id).filter(SavedSession::is_open).ok_or(Trouble::SignedOut)?;
        let folder = self.folder.clone();
        run(async move {
            let session = Session::resume(saved, &resident.hub)?;
            Home::open(session, resident.me, &folder).await
        })
        .await
    }

    /// Signs out. The hub hears of it if it can be reached, and forgets this phone.
    pub async fn leave(&self, home: Arc<Home>) {
        let id = home.id();
        self.change(|residents| {
            residents.iter_mut().filter(|other| other.id() == id).for_each(|one| one.is_in = false)
        });
        if let Some(locked) = self.saved(&id).map(SavedSession::locked) {
            self.save(&id, &locked);
        }
        let _ = run(async move {
            home.close();
            Ok(home.session.sign_out().await?)
        })
        .await;
    }

    /// Removes every trace of somebody from this phone. Sign out first.
    pub fn forget(&self, id: String) {
        if let Some(gone) = self.resident(&id) {
            let _ = std::fs::remove_dir_all(self.folder.join(gone.me.user_id.to_string()));
        }
        self.keychain.delete(id.clone());
        self.change(|residents| residents.retain(|other| other.id() != id));
    }

    /// Tells `finder` about every hub on this network, for as long as somebody holds the watch.
    pub fn look_around(&self, finder: Arc<dyn Finder>) -> Arc<Watch> {
        Watch::over(async move {
            let mut hubs = std::pin::pin!(nearby());
            while let Some(hub) = hubs.next().await {
                finder.found(Arc::new(Door { hub, link: None }));
            }
        })
    }

    /// Knocks at an address that somebody typed.
    pub async fn knock(&self, address: String) -> Result<Arc<Door>> {
        run(async move { Ok(Arc::new(Door { hub: FoundHub::find(&address).await?, link: None })) }).await
    }

    /// Follows an invitation, from a picture or a link.
    pub async fn follow_link(&self, link: String) -> Result<Arc<Door>> {
        let link: HubLink = link.parse().map_err(|_| Trouble::NotALink)?;
        run(async move { Ok(Arc::new(Door { hub: FoundHub::from_link(&link).await?, link: Some(link) })) }).await
    }

    /// Goes back to the hub of somebody who uses this phone and signed out.
    pub async fn return_to(&self, id: String) -> Result<Arc<Door>> {
        let known = self.resident(&id).ok_or(Trouble::SignedOut)?.hub;
        run(async move { Ok(Arc::new(Door { hub: FoundHub::find_again(&known).await?, link: None })) }).await
    }

    pub async fn sign_in(&self, door: Arc<Door>, username: String, password: String) -> Result<Arc<Home>> {
        // The hub then knows that it is the same phone.
        let id = format!("{}/{}", door.hub.key(), username.trim());
        let saved = self.saved(&id);
        let session = run(async move {
            Ok(match saved {
                Some(saved) => door.hub.sign_in_again(&saved, &password).await?,
                None => door.hub.sign_in(username.trim(), &password).await?,
            })
        })
        .await?;
        self.came_in(session).await
    }

    /// Makes an account with an invitation, or a new password with a link for that. `hub_name` is for a new hub.
    pub async fn sign_up(&self, door: Arc<Door>, form: NewAccount) -> Result<Arc<Home>> {
        let NewAccount { username, name, password, hub_name } = form;
        let form = SignUp { username, name, password, hub_name };
        let link = door.link.clone().ok_or(Trouble::NotALink)?;
        let session = run(async move { Ok(door.hub.sign_up(&link, form).await?) }).await?;
        self.came_in(session).await
    }
}

impl Phone {
    fn resident(&self, id: &str) -> Option<Resident> {
        let residents = self.residents.lock().unwrap_or_else(PoisonError::into_inner);
        residents.iter().find(|resident| resident.id() == id).cloned()
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Resident>)) {
        let mut residents = self.residents.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut residents);
        kept::write(&self.folder.join("people.json"), &*residents);
    }

    fn saved(&self, id: &str) -> Option<SavedSession> {
        serde_json::from_slice(&self.keychain.read(id.into())?).ok()
    }

    fn save(&self, id: &str, saved: &SavedSession) {
        let secret = serde_json::to_vec(saved).expect("a session can always be written as JSON");
        if !self.keychain.write(id.into(), secret) {
            tracing::warn!("the phone did not keep the secret, so the password is needed next time");
        }
    }

    async fn came_in(&self, session: Session) -> Result<Arc<Home>> {
        let folder = self.folder.clone();
        let home = run(async move {
            let me = session.me().await?;
            Home::open(session, me, &folder).await
        })
        .await?;
        let resident = Resident { hub: home.session.hub().known(), me: home.me.clone(), is_in: true };
        let id = resident.id();
        self.save(&id, &home.session.save());
        self.change(|residents| {
            residents.retain(|other| other.id() != id);
            residents.insert(0, resident);
        });
        Ok(home)
    }
}

/// Hears of hubs nearby.
#[uniffi::export(with_foreign)]
pub trait Finder: Send + Sync {
    fn found(&self, door: Arc<Door>);
}

/// A hub that was reached, before somebody comes in.
#[derive(uniffi::Object)]
pub struct Door {
    hub: FoundHub,
    link: Option<HubLink>,
}

/// What a hub says about itself before anybody is in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Doorplate {
    pub hub_name: String,
    /// The same for the same hub, whatever its address is.
    pub key: String,
    /// False for a new hub that nobody has set up.
    pub claimed: bool,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Invitation {
    pub purpose: Purpose,
    pub hub_name: String,
    /// Whose account it will be, if that is known.
    pub person: Option<String>,
    /// Whose password it changes.
    pub username: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Purpose {
    SetUpHub,
    Join,
    NewPassword,
}

#[derive(uniffi::Record)]
pub struct NewAccount {
    pub username: String,
    pub name: String,
    pub password: String,
    pub hub_name: Option<String>,
}

#[uniffi::export]
impl Door {
    pub fn plate(&self) -> Doorplate {
        let info = self.hub.info();
        Doorplate {
            hub_name: info.name.clone(),
            key: self.hub.key().to_string(),
            claimed: info.claimed,
            address: self.hub.address(),
        }
    }

    /// What the link is for that led here.
    pub async fn invitation(self: Arc<Self>) -> Result<Invitation> {
        run(async move {
            let details = self.hub.inspect(self.link.as_ref().ok_or(Trouble::NotALink)?).await?;
            Ok(Invitation {
                purpose: match details.purpose {
                    LinkPurpose::Claim => Purpose::SetUpHub,
                    LinkPurpose::Join => Purpose::Join,
                    LinkPurpose::Recover => Purpose::NewPassword,
                },
                hub_name: details.hub_name,
                person: details.person_name,
                username: details.username,
            })
        })
        .await
    }
}
