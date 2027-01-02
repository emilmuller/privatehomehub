use hub_protocol::{
    changes::DeletedBy,
    house::{
        AddDevice, AddNearby, AddedNearby, Adding, AirReport, AirTasks, AskGraph, ChangeAppliance, ChangeDevice,
        ChangeFloor, ChangeNearby, ChangeOtherApps, ChangePlaying, ChangeRoom, Command, Device, Floor, Graph, Inside, Invitation, Layout, Nearby,
        NewAppliance, NewFloor, NewRoom, OtherApps, PhoneRemote, Play, Playing, Removed, Room, ThreadNetwork, UseDevice,
    },
    plugins::{BuildPlugin, ChangePlugin, NewPlugin, PluginProgram, Plugins, Step},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

impl Session {
    /// Everything in the house that plugins know. Follow the topic [`HOUSE`](hub_protocol::house::HOUSE).
    pub async fn house(&self) -> Result<Vec<Device>, Error> {
        self.get("/house").await
    }

    /// The floors and rooms of the home. Follow the topics [`ROOMS`](hub_protocol::house::ROOMS),
    /// [`FLOORS`](hub_protocol::house::FLOORS) and `entities`, where their names are. A hub before 0.5.0 has none.
    pub async fn layout(&self) -> Result<Layout, Error> {
        self.get("/house/rooms").await
    }

    pub async fn add_room(&self, new: &NewRoom) -> Result<Room, Error> {
        self.post("/house/rooms", new).await
    }

    pub async fn change_room(&self, id: Uuid, change: &ChangeRoom) -> Result<Room, Error> {
        read(self.send(Method::PATCH, &format!("/house/rooms/{id}"), |request| request.json(change)).await?).await
    }

    /// The devices in it are in no room afterwards.
    pub async fn remove_room(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/house/rooms/{id}"), |request| request).await?).await
    }

    pub async fn add_floor(&self, new: &NewFloor) -> Result<Floor, Error> {
        self.post("/house/floors", new).await
    }

    pub async fn change_floor(&self, id: Uuid, change: &ChangeFloor) -> Result<Floor, Error> {
        read(self.send(Method::PATCH, &format!("/house/floors/{id}"), |request| request.json(change)).await?).await
    }

    /// Its rooms stay.
    pub async fn remove_floor(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/house/floors/{id}"), |request| request).await?).await
    }

    /// Adds a lamp or something else that isn't smart itself, with the devices that work it. It's one of the devices of
    /// [`house`](Self::house) then. A hub before 0.5.0 doesn't know any.
    pub async fn add_appliance(&self, new: &NewAppliance) -> Result<Device, Error> {
        self.post("/house/appliances", new).await
    }

    /// Everything that isn't the same for all devices, see [`change_device`](Self::change_device).
    pub async fn change_appliance(&self, id: Uuid, change: &ChangeAppliance) -> Result<Device, Error> {
        read(self.send(Method::PATCH, &format!("/house/appliances/{id}"), |request| request.json(change)).await?).await
    }

    /// The devices that worked it stay.
    pub async fn remove_appliance(&self, id: Uuid) -> Result<DeletedBy, Error> {
        read(self.send(Method::DELETE, &format!("/house/appliances/{id}"), |request| request).await?).await
    }

    /// Lets a device do something. `confirmed` says that somebody was asked, which careful commands need. How the
    /// device is afterwards comes with [`house`](Self::house).
    pub async fn use_device(&self, id: Uuid, command: &Command, confirmed: bool) -> Result<(), Error> {
        let does = UseDevice { command: command.clone(), confirmed };
        self.send(Method::POST, &format!("/house/{id}/do"), |request| request.json(&does)).await.map(drop)
    }

    /// Everything that a device says about itself, if its details have `inside`. Follow the topic
    /// [`inside_topic`](hub_protocol::house::inside_topic), which comes once after each time that this is asked.
    pub async fn inside_device(&self, id: Uuid) -> Result<Inside, Error> {
        self.get(&format!("/house/{id}/inside")).await
    }

    /// What one value of such a device was over a time.
    pub async fn graph_device(&self, id: Uuid, graph: &AskGraph) -> Result<Graph, Error> {
        read(self.send(Method::GET, &format!("/house/{id}/graph"), |request| request.query(graph)).await?).await
    }

    /// The picture of what a device plays, by the name that its details have for it.
    pub async fn device_cover(&self, id: Uuid, cover: Uuid) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/house/{id}/cover/{cover}"), |request| request).await?;
        Ok(response.bytes().await?.into())
    }

    /// The Thread network of the hub's own smart home. While it is looked at, its members are asked how they are connected.
    /// Follow the topic [`NETWORK`](hub_protocol::house::NETWORK), which comes once after each time that this is asked.
    pub async fn thread_network(&self) -> Result<ThreadNetwork, Error> {
        self.get("/house/network").await
    }

    /// The same as far as the hub knows it already. This asks nobody, and the topic doesn't come.
    pub async fn peek_at_thread_network(&self) -> Result<ThreadNetwork, Error> {
        self.get("/house/network?peek=true").await
    }

    /// The other apps that use what is in the hub, such as Apple Home, and what they see. The topic is
    /// [`OTHER_APPS`](hub_protocol::house::OTHER_APPS).
    pub async fn other_apps(&self) -> Result<OtherApps, Error> {
        self.get("/house/other-apps").await
    }

    /// How it stands after that, with the code for another app if one can be added now.
    pub async fn change_other_apps(&self, change: &ChangeOtherApps) -> Result<OtherApps, Error> {
        read(self.send(Method::PATCH, "/house/other-apps", |request| request.json(change)).await?).await
    }

    /// What a phone at home opens the remote control of this device with, if somebody has turned that on. The topic is
    /// [`PHONE_REMOTES`](hub_protocol::house::PHONE_REMOTES).
    pub async fn phone_remote(&self, device: Uuid) -> Result<Option<PhoneRemote>, Error> {
        self.get(&format!("/house/{device}/phone-remote")).await
    }

    /// Turns it on. If it is on already, nothing changes.
    pub async fn turn_on_phone_remote(&self, device: Uuid) -> Result<PhoneRemote, Error> {
        read(self.send(Method::POST, &format!("/house/{device}/phone-remote"), |request| request).await?).await
    }

    /// No phone can use the device any more with the code that there was.
    pub async fn turn_off_phone_remote(&self, device: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/house/{device}/phone-remote"), |request| request).await.map(drop)
    }

    /// The TVs and speakers in the network that aren't in the smart home yet. Follow the topic
    /// [`NEARBY`](hub_protocol::house::NEARBY). Whoever `looks` has all of them asked right now whether they are there.
    pub async fn nearby(&self, looks: bool) -> Result<Vec<Nearby>, Error> {
        self.get(if looks { "/house/nearby?looks=true" } else { "/house/nearby" }).await
    }

    /// Whether one of them is still suggested.
    pub async fn change_nearby(&self, change: &ChangeNearby) -> Result<(), Error> {
        self.send(Method::PATCH, "/house/nearby", |request| request.json(change)).await.map(drop)
    }

    /// Adds one of them. A TV may ask on its screen whether that's allowed.
    pub async fn add_nearby(&self, new: &AddNearby) -> Result<AddedNearby, Error> {
        self.post("/house/nearby", new).await
    }

    /// What devices play that comes from the hub. Follow the topic [`PLAYING`](hub_protocol::house::PLAYING).
    pub async fn playing(&self) -> Result<Vec<Playing>, Error> {
        self.get("/house/playing").await
    }

    /// Has a TV or speaker play photos, videos or music of the hub.
    pub async fn play_on(&self, device: Uuid, play: &Play) -> Result<Playing, Error> {
        self.post(&format!("/house/{device}/playing"), play).await
    }

    /// Goes to another one, or stays at this photo.
    pub async fn change_playing(&self, device: Uuid, change: ChangePlaying) -> Result<(), Error> {
        let path = format!("/house/{device}/playing");
        self.send(Method::PATCH, &path, |request| request.json(&change)).await.map(drop)
    }

    pub async fn stop_playing(&self, device: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/house/{device}/playing"), |request| request).await.map(drop)
    }

    /// The device that somebody adds right now, or that was the last one. Follow the topic
    /// [`ADDING`](hub_protocol::house::ADDING).
    pub async fn adding(&self) -> Result<Option<Adding>, Error> {
        self.get("/house/adding").await
    }

    /// Begins to add the device with this code. Until it has a network, the hub needs the Bluetooth of somebody next to it.
    pub async fn add_device(&self, new: &AddDevice) -> Result<Adding, Error> {
        self.post("/house/adding", new).await
    }

    pub async fn stop_adding(&self) -> Result<(), Error> {
        self.send(Method::DELETE, "/house/adding", |request| request).await.map(drop)
    }

    /// What there is to do over Bluetooth to add this device. This waits for a while until there is something.
    pub async fn air_tasks(&self, adding: Uuid, from: u64) -> Result<AirTasks, Error> {
        self.get(&format!("/house/adding/{adding}/air?from={from}")).await
    }

    /// What was heard there.
    pub async fn air_heard(&self, adding: Uuid, report: &AirReport) -> Result<(), Error> {
        let path = format!("/house/adding/{adding}/air");
        self.send(Method::POST, &path, |request| request.json(report)).await.map(drop)
    }

    /// Has a device forget this home, if its details have `inside`.
    pub async fn remove_device(&self, id: Uuid) -> Result<Removed, Error> {
        read(self.send(Method::DELETE, &format!("/house/{id}"), |request| request).await?).await
    }

    /// Has the hub look for new software for all of these devices now.
    pub async fn check_device_updates(&self) -> Result<(), Error> {
        self.send(Method::POST, "/house/updates", |request| request).await.map(drop)
    }

    /// Begins to give such a device the new software that there is for it. How it goes on is in [`inside_device`](Self::inside_device).
    pub async fn update_device(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/house/{id}/update"), |request| request).await.map(drop)
    }

    pub async fn stop_device_update(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/house/{id}/update"), |request| request).await.map(drop)
    }

    /// A code with which another app can add such a device as well.
    pub async fn invite_to_device(&self, id: Uuid) -> Result<Invitation, Error> {
        read(self.send(Method::POST, &format!("/house/{id}/invite"), |request| request).await?).await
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
