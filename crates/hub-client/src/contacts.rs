use hub_protocol::{
    Audience,
    contacts::{Contact, Contacts, ContactsFile, ImportContacts, ImportedContacts, Introduce, Known, Ways},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// The contacts of the family and of this person, and how to reach everybody at home.
    pub async fn contacts(&self) -> Result<Contacts, Error> {
        self.get("/contacts").await
    }

    /// Adds a contact, or changes the one that has this id. That also brings back one that was deleted.
    pub async fn save_contact(&self, contact: &Contact) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/contacts/{}", contact.id), |request| request.json(contact)).await.map(drop)
    }

    pub async fn remove_contact(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/contacts/{id}"), |request| request).await.map(drop)
    }

    /// Whose address something is, or that it is nobody's any more. Only this person ever hears of it.
    pub async fn introduce(&self, whose: &Introduce) -> Result<Option<Known>, Error> {
        Ok(self.send(Method::PUT, "/contacts/known", |request| request.json(whose)).await?.json().await?)
    }

    /// How to reach somebody who lives here.
    pub async fn save_ways(&self, person: Uuid, ways: &Ways) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/people/{person}/ways"), |request| request.json(ways)).await.map(drop)
    }

    /// The contacts of the family or the private ones, as a file that phones and other services can read.
    pub async fn export_contacts(&self, audience: Audience) -> Result<String, Error> {
        Ok(self.send(Method::GET, &format!("/contacts/export/{audience}"), |request| request).await?.text().await?)
    }

    /// Who is in a file from a phone or another service, before anybody adds them.
    pub async fn look_into_contacts(&self, file: &ImportContacts) -> Result<ContactsFile, Error> {
        self.post("/contacts/look", file).await
    }

    /// Reads a file from a phone or another service.
    pub async fn import_contacts(&self, file: &ImportContacts) -> Result<ImportedContacts, Error> {
        self.post("/contacts/import", file).await
    }
}
