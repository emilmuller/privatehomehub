use hub_protocol::{
    Audience,
    contacts::{
        AtHome, Belongs, Contact, ContactPicture, Contacts, ContactsFile, ImportContacts, ImportedContacts, Introduce,
        Known, Role, Ways,
    },
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Everybody whom the family and this person know, organizations included, and how to reach those at home.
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

    /// Somebody belongs to this home from now on, or doesn't any more. They stay the same person.
    pub async fn set_at_home(&self, person: Uuid, at_home: bool) -> Result<(), Error> {
        let path = format!("/people/{person}/at-home");
        self.send(Method::PUT, &path, |request| request.json(&AtHome { at_home })).await.map(drop)
    }

    /// Somebody belongs to this organization, and does this there.
    pub async fn belongs(&self, organization: Uuid, person: Uuid, role: &str) -> Result<Belongs, Error> {
        let (path, role) = (format!("/contacts/{organization}/people/{person}"), Role { role: role.into() });
        Ok(self.send(Method::PUT, &path, |request| request.json(&role)).await?.json().await?)
    }

    pub async fn leaves(&self, organization: Uuid, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/contacts/{organization}/people/{person}"), |request| request)
            .await
            .map(drop)
    }

    /// The pictures of all contacts that this person sees, and where each is from.
    pub async fn contact_pictures(&self) -> Result<Vec<ContactPicture>, Error> {
        self.get("/contacts/pictures").await
    }

    /// The picture of a contact, which is square.
    pub async fn contact_picture(&self, id: Uuid) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/contacts/{id}/picture"), |request| request).await?;
        Ok(response.bytes().await?.into())
    }

    /// Everybody who sees the contact sees this picture from now on.
    pub async fn choose_contact_picture(&self, id: Uuid, picture: Vec<u8>) -> Result<(), Error> {
        let picture = bytes::Bytes::from(picture);
        let path = format!("/contacts/{id}/picture");
        self.send(Method::PUT, &path, |request| request.body(picture.clone())).await.map(drop)
    }

    /// Takes away the picture that a contact has now.
    pub async fn remove_contact_picture(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/contacts/{id}/picture"), |request| request).await.map(drop)
    }

    /// The contact is this person of a connected home, and looks like they do there.
    pub async fn contact_is_person(&self, id: Uuid, person: Uuid) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/contacts/{id}/picture/person/{person}"), |request| request).await.map(drop)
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
