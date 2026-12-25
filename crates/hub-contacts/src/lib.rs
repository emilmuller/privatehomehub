//! How to reach people and businesses.
//!
//! Contacts are entities in the database of the family and in the private one of each person, so the AI, the search and the
//! wiki know them like anything else there. Somebody who lives here is no contact, but the ways to reach them are kept in
//! the same table.

mod cards;
mod routes;
mod store;

use hub_home::{Asking, Home, HomeError, PrivateHomes};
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

    async fn store(&self, me: Asking, audience: Audience) -> Result<Store> {
        let home = match self.private.owner(audience, me.user, me.person)? {
            Some(owner) => self.private.open(owner).await?.home,
            None => self.family.clone(),
        };
        Store::open(home, audience).await
    }

    /// Every one that somebody may see, the family's first.
    async fn stores(&self, me: Asking) -> Result<Vec<Store>> {
        let mut all = vec![Store::open(self.family.clone(), Audience::Home).await?];
        for (audience, own) in self.private.reach(me.user, me.person).await? {
            all.push(Store::open(own.home, audience).await?);
        }
        Ok(all)
    }

    /// What somebody may see.
    pub async fn all(&self, me: Asking) -> Result<contacts::Contacts> {
        let stores = self.stores(me).await?;
        let mut all = Vec::new();
        for store in &stores {
            all.extend(store.contacts().await?);
        }
        all.sort_by_cached_key(|contact| (contact.name.to_lowercase(), contact.id));
        Ok(contacts::Contacts { contacts: all, people: stores[0].people().await? })
    }

    /// Adds a contact, or changes the one with this id. It can move between the audiences of a person this way.
    pub async fn save(&self, me: Asking, contact: Contact) -> Result<()> {
        let contact = Contact {
            name: clean_name(&contact.name)?,
            about: contact.about.trim().chars().take(Contact::LONGEST).collect(),
            ways: contact.ways.clean(),
            ..contact
        };
        self.store(me, contact.audience).await?.save(&contact).await?;
        // In this order, so that it is there twice instead of nowhere if something goes wrong in between.
        for other in self.stores(me).await?.iter().filter(|store| store.audience() != contact.audience) {
            other.remove(contact.id).await?;
        }
        Ok(())
    }

    pub async fn remove(&self, me: Asking, id: Uuid) -> Result<()> {
        for store in self.stores(me).await? {
            if store.remove(id).await? {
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
    pub async fn import(&self, me: Asking, file: &ImportContacts) -> Result<ImportedContacts> {
        let cards = cards::read(&file.text, file.audience);
        if cards.is_empty() {
            return Err(ContactsError::Refused("There are no contacts in this file. Choose a vCard file (.vcf)"));
        }
        self.store(me, file.audience).await?.import(cards).await
    }

    /// The contacts of the family or the private ones, as a file that phones and other services can read.
    pub async fn export(&self, me: Asking, audience: Audience) -> Result<String> {
        Ok(cards::write(&self.store(me, audience).await?.contacts().await?))
    }

    /// Whoever has something with `beginning` in their name or address, for whoever writes to them.
    pub async fn emails(&self, me: Asking, beginning: &str) -> Result<Vec<(String, String)>> {
        let mut found = Vec::new();
        for store in self.stores(me).await? {
            found.extend(store.emails(beginning).await?);
        }
        Ok(found)
    }
}
