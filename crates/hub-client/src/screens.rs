use hub_protocol::screens::{Dock, Glances, Look, Screen, Touch};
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
        self.post(&format!("/screens/{id}"), &touch).await
    }

    /// What the screens have to say on Home, by their id.
    pub async fn glances(&self) -> Result<Glances, Error> {
        let here = [("time_zone", time_zone())];
        read(self.send(Method::GET, "/screens/glances", |request| request.query(&here)).await?).await
    }

    /// What this person pinned to their Home.
    pub async fn dock(&self) -> Result<Dock, Error> {
        self.get("/dock").await
    }

    pub async fn keep_dock(&self, dock: &Dock) -> Result<(), Error> {
        self.send(Method::PUT, "/dock", |request| request.json(dock)).await.map(drop)
    }

    /// Takes it out of the apps. What it showed stays.
    pub async fn remove_screen(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/screens/{id}"), |request| request).await.map(drop)
    }
}
