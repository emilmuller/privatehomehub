use hub_protocol::tables::{NamedThing, SetField, TableCard, TableChanged, TableRows, TableView, ThingFields};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, calendar::here};

/// The tables, and what is known about a thing, whatever it is.
impl Session {
    /// The tables that whoever is signed in may see, each of them once.
    pub async fn tables(&self) -> Result<Vec<TableCard>, Error> {
        self.get("/tables").await
    }

    /// Some of the rows of one, whoever they belong to.
    pub async fn table(&self, name: &str, view: &TableView) -> Result<TableRows, Error> {
        let address = here("/tables/rows");
        let sent = self.send(Method::GET, &address, |request| request.query(&[("name", name)]).query(view));
        Ok(sent.await?.json().await?)
    }

    /// Everything with this name that whoever is signed in may see.
    pub async fn things_called(&self, name: &str) -> Result<Vec<NamedThing>, Error> {
        let sent = self.send(Method::GET, "/things", |request| request.query(&[("name", name)]));
        Ok(sent.await?.json().await?)
    }

    /// All that whoever is signed in may see of it.
    pub async fn fields(&self, thing: Uuid) -> Result<ThingFields, Error> {
        self.get(&here(&format!("/things/{thing}/fields"))).await
    }

    /// Writes into one of its fields, which is made if there is none.
    pub async fn set_field(&self, thing: Uuid, field: &SetField) -> Result<TableChanged, Error> {
        let address = here(&format!("/things/{thing}/fields"));
        let sent = self.send(Method::PUT, &address, |request| request.json(field));
        Ok(sent.await?.json().await?)
    }
}
