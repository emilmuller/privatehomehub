//! How to reach people and businesses.
//!
//! Contacts are entities in the database of those who can see them, so the AI, the search and the wiki know them like
//! anything else there, and know nothing of those that are for somebody else. Whoever adds one is the only one who can see
//! it, until they share it. Then it moves into the database of those others, with everything that belongs to it.
//!
//! Somebody who lives here is no contact. Everyone at home knows them, and the ways to reach them are kept in the same
//! table.

mod cards;
mod noticing;
mod routes;
mod sharing;
mod store;

use hub_home::{Asking, Home, HomeError, Moving, PrivateHomes, may_move, move_between};
use hub_protocol::{
    Audience, NameError, clean_name,
    contacts::{self, Contact, EditContact, ImportContacts, ImportedContacts, PersonWays, Way, Ways},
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
    store::furnish(&home).await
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

    /// One of those that somebody may see, and where it is.
    async fn find(&self, me: Asking, id: Uuid) -> Result<Option<(Store, Contact)>> {
        for store in self.stores(me).await? {
            if let Some(contact) = store.contact(id).await? {
                return Ok(Some((store, contact)));
            }
        }
        Ok(None)
    }

    pub async fn one(&self, me: Asking, id: Uuid) -> Result<Contact> {
        self.find(me, id).await?.map(|(_, contact)| contact).ok_or(ContactsError::NotFound)
    }

    /// Those with all of these words in what is known about them.
    pub async fn search(&self, me: Asking, text: &str) -> Result<Vec<Contact>> {
        let words: Vec<String> = text.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let mut all = self.all(me).await?.contacts;
        all.retain(|contact| {
            let known = contact.words().to_lowercase();
            words.iter().all(|word| known.contains(word))
        });
        Ok(all)
    }

    /// What those in one database are called: the family's, or that of an account or a circle. Whoever calls this has made
    /// sure that they may see it.
    pub async fn names(&self, owner: Option<Uuid>) -> Result<Vec<(Uuid, String)>> {
        let home = match owner {
            None => self.family.clone(),
            Some(owner) => match self.private.open_if_there(owner).await? {
                Some(own) => own.home,
                None => return Ok(Vec::new()),
            },
        };
        let contacts = Store::open(home, Audience::Home).await?.contacts().await?;
        Ok(contacts.into_iter().map(|contact| (contact.id, contact.name)).collect())
    }

    /// Changes the contact with this id, or adds it. A new one is only for whoever adds it, unless they say otherwise.
    pub async fn save(&self, me: Asking, id: Uuid, edit: EditContact) -> Result<Contact> {
        let there = self.find(me, id).await?;
        let now = there.as_ref().map(|(_, contact)| contact.audience);
        let contact = edit.change(there.map_or(Contact { id, ..Contact::new() }, |(_, contact)| contact));
        let contact = Contact {
            name: clean_name(&contact.name)?,
            about: contact.about.trim().chars().take(Contact::LONGEST).collect(),
            ways: contact.ways.clean(),
            ..contact
        };
        if now.is_some_and(|now| now != contact.audience) {
            self.show_to(me, id, contact.audience).await?;
        }
        let store = self.store(me, contact.audience).await?;
        store.save(&contact).await?;
        store.contact(id).await?.ok_or(ContactsError::NotFound)
    }

    /// Lets these people see it from now on, and nobody else. It takes along whatever belongs to it.
    pub async fn show_to(&self, me: Asking, id: Uuid, audience: Audience) -> Result<()> {
        let (from, contact) = self.find(me, id).await?.ok_or(ContactsError::NotFound)?;
        if from.audience() == audience {
            return Ok(());
        }
        // Of the oldest ones nobody knows who added them. Whoever sees one of those can still decide.
        may_move(contact.added_by.or(Some(me.person)), me.person, from.audience(), audience)?;
        let to = self.store(me, audience).await?;
        let moving = Moving { rows: vec![("entities", "id", id)], ..Moving::default() };
        Ok(move_between(from.home(), to.home(), &self.family, &moving).await?)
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
