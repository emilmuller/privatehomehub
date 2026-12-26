use hub_protocol::{
    customize::{Arrangement, Customization, Customize},
    screens::{Glances, Look, Screen, ShowProgram, Touch, Widget},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read, time_zone};

/// Screens that the AI made.
impl Session {
    pub async fn screens(&self) -> Result<Vec<Screen>, Error> {
        self.get("/screens").await
    }

    /// Shows a screen, after doing what somebody asked for if there is something. Whatever its program has to say when
    /// it refuses is for the person.
    pub async fn screen(&self, id: Uuid, touch: &Touch) -> Result<Look, Error> {
        let touch = Touch { time_zone: Some(time_zone()), ..touch.clone() };
        let path = format!("/screens/{id}");
        if touch.only_looks() { self.ask(&path, &touch).await } else { self.post(&path, &touch).await }
    }

    /// A file of a library that a program on this device imports, by its place in `OnDevice::libraries`.
    pub async fn library(&self, place: &str) -> Result<Vec<u8>, Error> {
        let response = self.get_picture(&format!("/libraries/{place}")).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// A PNG of a program that this device can't run.
    pub async fn picture_of_program(&self, wanted: &ShowProgram) -> Result<Vec<u8>, Error> {
        let path = "/ai/programs/picture";
        let response = self.send_large(Method::POST, path, |request| request.json(wanted)).await?;
        Ok(response.bytes().await?.to_vec())
    }

    /// The one on which people find something from the database, if there is one.
    pub async fn screen_showing(&self, thing: Uuid) -> Result<Option<Uuid>, Error> {
        self.get(&format!("/screens/showing/{thing}")).await
    }

    /// What the screens have to say on Home, by their id.
    pub async fn glances(&self) -> Result<Glances, Error> {
        let here = [("time_zone", time_zone())];
        read(self.send(Method::GET, "/screens/glances", |request| request.query(&here)).await?).await
    }

    /// The widgets that the screens bring, in the order in which people should find them.
    pub async fn widgets(&self) -> Result<Vec<Widget>, Error> {
        let here = [("time_zone", time_zone())];
        read(self.send(Method::GET, "/screens/widgets", |request| request.query(&here)).await?).await
    }

    /// How the pages of the app are for this person.
    pub async fn arrangement(&self) -> Result<Arrangement, Error> {
        self.get("/arrangement").await
    }

    /// How they are for everyone, without what this person has changed for themselves.
    pub async fn arrangement_of_everyone(&self) -> Result<Arrangement, Error> {
        self.get("/arrangement?for_everyone=true").await
    }

    /// Pins, hides or renames pages.
    pub async fn customize(&self, wanted: &Customize) -> Result<Customization, Error> {
        self.post("/customizations", wanted).await
    }

    /// Everything that was changed about the app, the newest first.
    pub async fn customizations(&self) -> Result<Vec<Customization>, Error> {
        self.get("/customizations").await
    }

    pub async fn undo_customization(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/customizations/{id}/undo"), |request| request).await.map(drop)
    }

    /// Does again what somebody has undone, or brings an earlier version of a screen back.
    pub async fn restore_customization(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/customizations/{id}/restore"), |request| request).await.map(drop)
    }

    /// Takes it out of the apps. What it showed stays.
    pub async fn remove_screen(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/screens/{id}"), |request| request).await.map(drop)
    }
}
