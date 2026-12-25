//! How to reach people and businesses.
//!
//! Contacts are entities in the database of the family and in the private one of each person, so the AI, the search and the
//! wiki know them like anything else there. Somebody who lives here is no contact, but the ways to reach them are kept in
//! the same table.

mod cards;
mod routes;
mod store;

use hub_home::{Home, HomeError, PrivateHomes};
use hub_protocol::{
    Audience, NameError, clean_name,
    contacts::{self, Contact, ImportContacts, ImportedContacts, PersonWays, Way, Ways},
};
use uuid::Uuid;

pub use routes::router;
use store::Store;

#[derive(Debug, thiserror::Error)]
pub enum ContactsError {
    #[error("this contact does not exist")]
    NotFound,
    #[error("A name {0}")]
    Name(#[from] NameError),
    /// Shown to people as it is.
    #[error("{0}")]
    Refused(&'static str),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error("the database failed")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = ContactsError> = std::result::Result<T, E>;

/// The contacts of the family and of each person. Cheap to clone.
#[derive(Clone)]
pub struct Contacts {
    family: Home,
    private: PrivateHomes,
}

/// Puts the table into a database. Whoever opens one does this before the AI can use it.
pub async fn furnish(home: Home) -> Result<()> {
    Store::prepare(&home).await
}

impl Contacts {
    pub fn new(family: Home, private: PrivateHomes) -> Self {
        Self { family, private }
    }

    async fn store(&self, user: Uuid, audience: Audience) -> Result<Store> {
        let home = match audience {
            Audience::Home => self.family.clone(),
            Audience::Private => self.private.open(user).await?.home,
        };
        Store::open(home, audience).await
    }

    /// What an account may see. `user` is the id of the account.
    pub async fn all(&self, user: Uuid) -> Result<contacts::Contacts> {
        let family = self.store(user, Audience::Home).await?;
        let mut all = family.contacts().await?;
        all.extend(self.store(user, Audience::Private).await?.contacts().await?);
        all.sort_by_cached_key(|contact| (contact.name.to_lowercase(), contact.id));
        Ok(contacts::Contacts { contacts: all, people: family.people().await? })
    }

    /// Adds a contact, or changes the one with this id. It can move between the family and the person this way.
    pub async fn save(&self, user: Uuid, contact: Contact) -> Result<()> {
        let contact = Contact {
            name: clean_name(&contact.name)?,
            about: contact.about.trim().chars().take(Contact::LONGEST).collect(),
            ways: contact.ways.clean(),
            ..contact
        };
        let other = match contact.audience {
            Audience::Home => Audience::Private,
            Audience::Private => Audience::Home,
        };
        self.store(user, contact.audience).await?.save(&contact).await?;
        // In this order, so that it is there twice instead of nowhere if something goes wrong in between.
        self.store(user, other).await?.remove(contact.id).await?;
        Ok(())
    }

    pub async fn remove(&self, user: Uuid, id: Uuid) -> Result<()> {
        for audience in [Audience::Home, Audience::Private] {
            if self.store(user, audience).await?.remove(id).await? {
                return Ok(());
            }
        }
        Err(ContactsError::NotFound)
    }

    /// Whoever calls this has made sure that `person` may be changed.
    pub async fn save_person(&self, person: Uuid, ways: Ways) -> Result<()> {
        let family = Store::open(self.family.clone(), Audience::Home).await?;
        if family.save_person(&PersonWays { person, ways: ways.clean() }).await? {
            Ok(())
        } else {
            Err(ContactsError::NotFound)
        }
    }

    /// Reads the contacts of a phone or another service. Whoever is there already only gets what is new about them.
    pub async fn import(&self, user: Uuid, file: &ImportContacts) -> Result<ImportedContacts> {
        let cards = cards::read(&file.text, file.audience);
        if cards.is_empty() {
            return Err(ContactsError::Refused("There are no contacts in this file. Choose a vCard file (.vcf)"));
        }
        self.store(user, file.audience).await?.import(cards).await
    }

    /// The contacts of the family or the private ones, as a file that phones and other services can read.
    pub async fn export(&self, user: Uuid, audience: Audience) -> Result<String> {
        Ok(cards::write(&self.store(user, audience).await?.contacts().await?))
    }

    /// Whoever has something with `beginning` in their name or address, for whoever writes to them.
    pub async fn emails(&self, user: Uuid, beginning: &str) -> Result<Vec<(String, String)>> {
        let mut found = Vec::new();
        for audience in [Audience::Home, Audience::Private] {
            found.extend(self.store(user, audience).await?.emails(beginning).await?);
        }
        Ok(found)
    }
}
