use hub_protocol::{
    house::{ChangeDevice, Command, Device, UseDevice},
    plugins::{BuildPlugin, ChangePlugin, NewPlugin, PluginProgram, Plugins, Step},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

impl Session {
    /// Everything in the house that plugins know. Follow the topic [`HOUSE`](hub_protocol::house::HOUSE).
    pub async fn house(&self) -> Result<Vec<Device>, Error> {
        self.get("/house").await
    }

    /// Lets a device do something. `confirmed` says that somebody was asked, which careful commands need. How the
    /// device is afterwards comes with [`house`](Self::house).
    pub async fn use_device(&self, id: Uuid, command: &Command, confirmed: bool) -> Result<(), Error> {
        let does = UseDevice { command: command.clone(), confirmed };
        self.send(Method::POST, &format!("/house/{id}/do"), |request| request.json(&does)).await.map(drop)
    }

    /// Calls it something else, puts it in another room or hides it, for everybody at home.
    pub async fn change_device(&self, id: Uuid, change: &ChangeDevice) -> Result<Device, Error> {
        Ok(self.send(Method::PATCH, &format!("/house/{id}"), |request| request.json(change)).await?.json().await?)
    }

    /// The plugins of the hub, for its owner. Follow the topic [`PLUGINS`](hub_protocol::plugins::PLUGINS).
    pub async fn plugins(&self) -> Result<Plugins, Error> {
        self.get("/plugins").await
    }

    /// Adds one that comes with the hub. It may ask for something more, and nothing is kept until it has that.
    pub async fn add_plugin(&self, new: &NewPlugin) -> Result<Step, Error> {
        self.post("/plugins", new).await
    }

    /// Adds a program, or a new version of one.
    pub async fn build_plugin(&self, new: &BuildPlugin) -> Result<Step, Error> {
        self.post("/plugins/build", new).await
    }

    pub async fn change_plugin(&self, id: Uuid, change: &ChangePlugin) -> Result<Step, Error> {
        self.post(&format!("/plugins/{id}"), change).await
    }

    /// Takes everything that it brought along.
    pub async fn remove_plugin(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/plugins/{id}"), |request| request).await.map(drop)
    }

    pub async fn plugin_program(&self, id: Uuid) -> Result<PluginProgram, Error> {
        self.get(&format!("/plugins/{id}/program")).await
    }
}
