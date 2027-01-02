//! Plugins: small programs that connect the hub with something else, such as Home Assistant.
//!
//! A plugin is one program in JavaScript. Some come with the hub, and the AI writes the others when somebody wants
//! something that is not there. Both are the same thing and run in the same way.
//!
//! - It says what it needs to know (`settings`), where it goes (`reaches`) and what it brings (`tables`). Apps make the
//!   form for the settings out of that, so a plugin needs no page of its own.
//! - `keep_up` runs for as long as the plugin is on, and writes what it hears into the home. See [`tables`].
//! - `control` does something with a device, and `actions` are whatever else it can do, for the AI.
//!
//! It is far from everything else in the hub: it has no files, sees none of the family's data, never sees a password,
//! and gets nowhere that the owner has not agreed to. See [`program`] and [`outside`].
//!
//! What it brings are rows in the home. Everything that works with those works with every plugin: the page with the
//! house, the AI, the screens it builds and the schedules that watch something.

mod appliances;
mod cover;
mod firmware;
mod for_home;
mod house;
mod layout;
mod lent;
mod manifest;
mod noticing;
mod old_appliances;
mod outside;
mod own;
mod program;
mod routes;
mod store;
mod tables;
mod turns;
mod work;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_firmware::Register;
use hub_home::{Home, HomeError, Journal};
use hub_house_line::{Ask, Guest, LineError, Medium, OldDevice, OtherAppsNow, Rooms};
use hub_live::{Live, To};
use hub_protocol::{
    house::{
        AUTOMATIC, AddDevice, AddNearby, AddedNearby, Adding, AirReport, AirTasks, AskGraph, ChangeAppliance, ChangeDevice,
        ChangeNearby, ChangeOtherApps, Command, Device, Graph, Inside, Invitation, LATER, Layout, Link, Nearby,
        NewAppliance, OWN, OldAppliance, OtherApps, Removed, ThreadNetwork,
    },
    plugins::{
        About, ActionAbout, BuildPlugin, ChangePlugin, Given, NewPlugin, Offer, PLUGINS, Plugin, PluginProgram,
        PluginState, Plugins as List, SettingKind, Step,
    },
};
use hub_safe::Safe;
use jiff::tz::TimeZone;
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use sqlx::{PgPool, types::Json};
use tokio::sync::{Mutex, broadcast};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

use firmware::Makers;
use manifest::{Manifest, Moved};
use outside::{Clients, Secrets};
pub use own::FromRules;
use own::Own;
use program::{Log, Outcome, SharedSecrets, Task, World};
pub use routes::router;
use store::{Row, Store};
use tables::Tables;
pub use tables::furnish;
use turns::Turns;

/// How to write a plugin, for the AI.
pub const GUIDE: &str = include_str!("guide.md");

/// The plugins that come with the hub.
const BUILT_IN: &[(&str, &str)] = &[
    ("home-assistant", include_str!("home_assistant.js")),
    ("melcloud", include_str!("melcloud.js")),
    ("melcloud-home", include_str!("melcloud_home.js")),
];

/// Somebody waits for these.
const SIGN_IN_WITHIN: Duration = Duration::from_secs(60);
const DO_WITHIN: Duration = Duration::from_secs(20);
/// How long it takes until one that has just been added has brought its devices, or says why not.
const STARTS_WITHIN: Duration = Duration::from_secs(40);

#[derive(Debug, thiserror::Error)]
pub enum PluginsError {
    #[error("there is no such thing")]
    NotFound,
    /// Words for people.
    #[error("{0}")]
    Refused(String),
    /// Words for whoever wrote the program.
    #[error("{0}")]
    Program(String),
    #[error(transparent)]
    Safe(#[from] hub_safe::Error),
    #[error(transparent)]
    Home(#[from] HomeError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = PluginsError> = std::result::Result<T, E>;

/// What a plugin can do for the AI, besides its devices.
#[derive(Debug, Clone)]
pub struct Ability {
    pub plugin: Uuid,
    pub name: String,
    pub actions: BTreeMap<String, ActionAbout>,
    pub tables: BTreeMap<String, String>,
    /// The services on the internet that it talks to.
    pub reaches: Vec<String>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Plugins(Arc<Inner>);

/// How plugins reach the services that they name.
pub struct Services {
    /// False in tests, which run the services of others on the same computer.
    pub only_public: bool,
    /// Another address for some of them, by their host.
    pub instead: BTreeMap<String, Url>,
}

/// The hub's own smart home, which is a program next to it.
pub struct SmartHome {
    /// Where it has its files.
    pub folder: PathBuf,
    /// Where the makers of devices say which software there is, see [`hub_firmware::REGISTER`].
    pub register: Url,
}

struct Inner {
    store: Store,
    safe: Safe,
    home: Home,
    live: Live,
    clients: Clients,
    only_public: bool,
    built_in: BTreeMap<&'static str, (Arc<str>, Arc<Manifest>)>,
    own: Own,
    makers: Makers,
    /// The oldest first.
    added: RwLock<Vec<Arc<Added>>>,
    /// Two changes at the same time would get in each other's way.
    changing: Mutex<()>,
    turns: Turns,
    covers: cover::Covers,
    stop: CancellationToken,
}

/// A plugin that is in use, as it is until somebody changes it. Then there is a new one of these.
struct Added {
    row: Row,
    code: Arc<str>,
    /// Or why it cannot be read, after an update of the hub perhaps.
    manifest: Result<Arc<Manifest>, String>,
    tables: Arc<Tables>,
    secrets: SharedSecrets,
    log: Log,
    state: RwLock<PluginState>,
    stop: CancellationToken,
    /// Taken while it works, so that the next one waits until this one is gone.
    at_work: Arc<Mutex<()>>,
}

fn secret(plugin: Uuid, name: &str) -> String {
    format!("plugin/{plugin}/{name}")
}

impl Plugins {
    pub async fn open(
        pool: PgPool,
        safe: Safe,
        home: Home,
        live: Live,
        journal: Journal,
        SmartHome { folder, register }: SmartHome,
        Services { only_public, instead }: Services,
    ) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        let mut built_in = BTreeMap::new();
        for (key, code) in BUILT_IN {
            let manifest = program::read((*code).to_owned(), only_public).await;
            let manifest = manifest.map_err(|why| anyhow::anyhow!("The plugin {key} is broken: {why}"))?;
            built_in.insert(*key, (Arc::from(*code), Arc::new(manifest)));
        }
        let plugins = Self(Arc::new(Inner {
            own: Own::new(folder.clone(), home.clone(), live.clone()),
            makers: Makers::new(Register::new(register)?, journal, folder),
            store: Store(pool),
            safe,
            home,
            live,
            clients: Clients::new(only_public, instead)?,
            only_public,
            built_in,
            added: RwLock::default(),
            changing: Mutex::default(),
            turns: Turns::default(),
            covers: cover::Covers::default(),
            stop: CancellationToken::new(),
        }));
        for row in plugins.0.store.all().await? {
            let added = plugins.prepare(row, Arc::default()).await?;
            plugins.0.added.write().push(added);
        }
        Ok(plugins)
    }

    /// Lets all of them work, until [`stop`](Self::stop).
    pub fn start(&self) {
        tokio::spawn(work::keep_up_own(self.clone(), self.0.stop.clone()));
        let (checks, stop) = (self.clone(), self.0.stop.clone());
        tokio::spawn(async move { stop.run_until_cancelled(checks.keep_checking()).await });
        self.added().into_iter().for_each(|added| self.set_to_work(added));
    }

    pub async fn stop(&self) {
        self.0.stop.cancel();
        for added in self.added() {
            let _ = tokio::time::timeout(Duration::from_secs(3), added.at_work.lock()).await;
        }
    }

    fn added(&self) -> Vec<Arc<Added>> {
        self.0.added.read().clone()
    }

    fn one(&self, id: Uuid) -> Result<Arc<Added>> {
        self.added().into_iter().find(|added| added.row.id == id).ok_or(PluginsError::NotFound)
    }

    fn tell(&self) {
        // Only administrators can look at them, but everybody sees what comes from them.
        self.0.live.tell(To::Everyone, PLUGINS);
    }

    async fn prepare(&self, row: Row, at_work: Arc<Mutex<()>>) -> Result<Arc<Added>> {
        let (code, manifest) = match (&row.built_in, &row.code) {
            (Some(key), _) => match self.0.built_in.get(key.as_str()) {
                Some((code, manifest)) => (code.clone(), Ok(manifest.clone())),
                None => ("".into(), Err("This version of the hub doesn't have this plugin".into())),
            },
            (None, code) => {
                let code = code.clone().unwrap_or_default();
                let manifest = program::read(code.clone(), self.0.only_public).await;
                (code.into(), manifest.map(Arc::new))
            }
        };
        let mut secrets = Secrets::default();
        for name in self.0.safe.names(&secret(row.id, "")) {
            if let Some(value) = self.0.safe.get(&name)? {
                secrets.put(name.rsplit('/').next().unwrap_or_default(), value);
            }
        }
        let own = manifest.as_ref().map(|manifest| manifest.tables.clone()).unwrap_or_default();
        let state = match &manifest {
            Err(why) => PluginState::Trouble { why: why.clone(), broken: true },
            Ok(_) if !row.ready => PluginState::Unfinished,
            Ok(_) => PluginState::Starting,
        };
        Ok(Arc::new(Added {
            tables: Arc::new(Tables::new(self.0.home.clone(), row.id, own, self.0.own.changes.clone())),
            row,
            code,
            manifest,
            secrets: Arc::new(RwLock::new(secrets)),
            log: Log::default(),
            state: RwLock::new(state),
            stop: self.0.stop.child_token(),
            at_work,
        }))
    }

    /// Puts it in the place of the one that was there, which stops.
    async fn put(&self, row: Row) -> Result<Arc<Added>> {
        let before = self.one(row.id).ok();
        let at_work = before.as_ref().map(|before| before.at_work.clone()).unwrap_or_default();
        let added = self.prepare(row, at_work).await?;
        if let Some(before) = &before {
            before.stop.cancel();
        }
        {
            let mut all = self.0.added.write();
            match all.iter_mut().find(|known| known.row.id == added.row.id) {
                Some(known) => *known = added.clone(),
                None => all.push(added.clone()),
            }
        }
        self.set_to_work(added.clone());
        self.tell();
        Ok(added)
    }

    fn set_to_work(&self, added: Arc<Added>) {
        if added.manifest.is_ok() && added.row.ready && !added.row.paused {
            tokio::spawn(work::keep_up(self.clone(), added));
        } else if added.row.ready {
            tokio::spawn(work::rest(added));
        }
    }

    async fn zone(&self) -> TimeZone {
        let zone = self.0.home.time_zone().await.ok().flatten();
        zone.and_then(|name| TimeZone::get(&name).ok()).unwrap_or_else(TimeZone::system)
    }

    /// Everything that a program of `added` works with.
    async fn world(&self, added: &Arc<Added>, manifest: &Manifest) -> World {
        let (safe, id) = (self.0.safe.clone(), added.row.id);
        let keep = move |name: &str, value: Option<&str>| {
            let kept = match value {
                Some(value) => safe.put(&secret(id, name), value),
                None => safe.remove(&secret(id, name)),
            };
            kept.map_err(|error| {
                tracing::error!("A plugin cannot keep {name}: {error}");
                "The hub couldn't save that".to_owned()
            })
        };
        World {
            doors: manifest.doors(&self.0.clients, &added.row.given),
            secrets: added.secrets.clone(),
            settings: settings(&added.row.given),
            tables: Some(added.tables.clone()),
            log: added.log.clone(),
            zone: self.zone().await,
            keep: Arc::new(keep),
            works: Arc::new(|| {}),
        }
    }

    /// Runs something that somebody waits for.
    async fn run(&self, added: &Arc<Added>, task: Task) -> Result<Value> {
        let manifest = added.manifest.clone().map_err(PluginsError::Program)?;
        if added.row.paused {
            return Err(PluginsError::Refused(format!("{} is paused", manifest.about.name)));
        }
        if !added.row.ready {
            return Err(PluginsError::Refused(format!("{} isn't set up yet", manifest.about.name)));
        }
        let world = self.world(added, &manifest).await;
        let log = world.log.clone();
        let within = Some(DO_WITHIN);
        match program::run(added.code.clone(), world, task, added.stop.clone(), within).await {
            Outcome::Done(value) => Ok(value),
            Outcome::Refused { why, .. } | Outcome::Asks { why, .. } => Err(PluginsError::Refused(why)),
            Outcome::Stopped => Err(PluginsError::Refused(format!("{} was just changed", manifest.about.name))),
            Outcome::Broken(why) => {
                log.note(&format!("Error in the program: {why}"));
                let name = &manifest.about.name;
                Err(PluginsError::Refused(format!("{name} has an error in its program: {why}")))
            }
        }
    }

    pub async fn list(&self) -> List {
        let offers = self.0.built_in.iter();
        let offers = offers.map(|(key, (_, manifest))| Offer { key: (*key).into(), about: manifest.about.clone() });
        let mut added = Vec::new();
        for one in self.added() {
            added.push(self.describe(&one).await);
        }
        List { offers: offers.collect(), added }
    }

    async fn describe(&self, added: &Added) -> Plugin {
        let about = match &added.manifest {
            Ok(manifest) => manifest.about.clone(),
            Err(_) => About {
                name: "A plugin that does not work".into(),
                icon: hub_icons::find("plug").unwrap_or_default().into(),
                about: String::new(),
                settings: vec![],
                reaches: vec![],
            },
        };
        let secrets = added.secrets.read().names().map(str::to_owned).collect();
        Plugin {
            id: added.row.id,
            about,
            account: added.row.account.clone(),
            made_here: added.row.built_in.is_none(),
            paused: added.row.paused,
            state: added.state(),
            devices: added.tables.sizes().await.get(tables::DEVICES).copied().unwrap_or_default() as u32,
            given: added.row.given.0.clone(),
            secrets,
        }
    }

    pub async fn program(&self, id: Uuid) -> Result<PluginProgram> {
        let added = self.one(id)?;
        Ok(PluginProgram {
            plugin: self.describe(&added).await,
            code: added.code.to_string(),
            log: added.log.read(),
            tables: added.tables.sizes().await,
        })
    }

    /// What a program says about itself, or what is wrong with it.
    pub async fn read(&self, code: &str) -> Result<About> {
        let manifest = program::read(code.to_owned(), self.0.only_public).await.map_err(PluginsError::Program)?;
        Ok(manifest.about)
    }

    async fn add(&self, by: Uuid, new: NewPlugin) -> Result<Step> {
        let _changing = self.0.changing.lock().await;
        let Some((code, manifest)) = self.0.built_in.get(new.key.as_str()) else {
            return Err(PluginsError::NotFound);
        };
        let row = Row {
            id: Uuid::now_v7(),
            built_in: Some(new.key),
            given: Json::default(),
            account: None,
            ready: false,
            paused: false,
            code: None,
        };
        let (row, kept) = match self.set_up(row, code, manifest, new.given, Secrets::default()).await? {
            Ok(done) => done,
            Err(asks) => return Ok(asks),
        };
        self.0.store.add(&row, by).await?;
        self.keep_all(row.id, &kept)?;
        self.done(self.put(row).await?).await
    }

    /// The plugin that connects with the same as `service` of Home Assistant.
    fn like(&self, service: &str) -> Option<(&'static str, &Arc<Manifest>)> {
        let all = self.0.built_in.iter().map(|(key, (_, manifest))| (*key, manifest));
        all.into_iter().find(|(_, manifest)| manifest.is_like(service))
    }

    /// The one that is there for the same sign-in, or that waits for one.
    fn same(&self, key: &str, moved: &Moved) -> Option<Arc<Added>> {
        let is_it = |added: &Arc<Added>| {
            let given = &added.row.given;
            let is_same = |(name, value): (&String, &String)| given.get(name).is_none_or(|known| known == value);
            added.row.built_in.as_deref() == Some(key) && moved.given.iter().all(is_same)
        };
        let mut all: Vec<_> = self.added().into_iter().filter(is_it).collect();
        all.sort_by_key(|added| !added.row.ready);
        all.into_iter().next()
    }

    /// Whether there is nothing to do for it. One that somebody has paused is left alone.
    fn is_connected(&self, key: &str, moved: &Moved) -> bool {
        self.same(key, moved).is_some_and(|added| match added.state() {
            _ if added.row.paused => true,
            PluginState::Starting | PluginState::Working => true,
            PluginState::Unfinished | PluginState::Trouble { .. } => false,
        })
    }

    /// How the hub connects with a service that Home Assistant was connected with. `saved` is what that has kept for each of
    /// the connections.
    pub fn link(&self, service: &str, saved: &[Map<String, Value>]) -> Link {
        let Some((key, manifest)) = self.like(service) else { return Link::Unknown };
        let moved: Vec<_> = saved.iter().filter_map(|saved| manifest.moved(service, saved)).collect();
        match moved.iter().all(|moved| self.is_connected(key, moved)) {
            _ if moved.is_empty() => Link::Plugin,
            true => Link::Connected,
            false => Link::SignIn,
        }
    }

    /// Adds the plugin for a service of Home Assistant, signed in with what that has saved. Returns when it has brought its
    /// devices. If that isn't accepted any more, it stays, so that somebody only has to sign in again.
    /// The devices are called what they were `called` there, and come into the same rooms.
    pub async fn move_in(
        &self,
        by: Uuid,
        service: &str,
        saved: &[Map<String, Value>],
        called: &[OldDevice],
    ) -> Result<Link> {
        let (key, manifest) = self.like(service).ok_or(PluginsError::NotFound)?;
        for moved in saved.iter().filter_map(|saved| manifest.moved(service, saved)) {
            if self.is_connected(key, &moved) {
                continue;
            }
            let known = self.same(key, &moved).map(|added| added.row.clone());
            let id = match moved.kept.is_empty() {
                true => match self.enter(by, key, known, moved.given).await {
                    Ok(Step::Done { plugin }) => plugin.id,
                    Ok(Step::Asks { why, .. }) | Err(PluginsError::Refused(why)) => return Ok(Link::Failed { why }),
                    Err(error) => return Err(error),
                },
                false => self.take_sign_in(by, key, known, manifest, moved).await?,
            };
            if let Some(why) = self.trouble_of(id).await {
                return Ok(Link::Failed { why });
            }
            self.call(id, called).await?;
        }
        Ok(Link::Connected)
    }

    /// Calls the new devices of a plugin what they were called before, and puts them where they were. What somebody has
    /// chosen here stays.
    async fn call(&self, plugin: Uuid, called: &[OldDevice]) -> Result<()> {
        let all = self.devices().await?;
        for old in called {
            // Such as “Heat pump fan speed” for “Heat pump”.
            let is_part = |name: &str| name.strip_prefix(&*old.name).is_some_and(|rest| rest.starts_with(' '));
            for device in all.iter().filter(|device| device.plugin == plugin) {
                let is_it = device.name == old.name;
                let belongs_there = device.room_id.is_none() && !device.details.is_outside;
                let change = ChangeDevice {
                    name: old.called.clone().filter(|_| is_it),
                    room: old.room.clone().filter(|_| belongs_there && (is_it || is_part(&device.name))),
                    only_this_part: true,
                    ..ChangeDevice::default()
                };
                if change.name.is_some() || change.room.is_some() {
                    self.change_device(device.id, change, true).await?;
                }
            }
        }
        Ok(())
    }

    async fn enter(&self, by: Uuid, key: &str, known: Option<Row>, given: Given) -> Result<Step> {
        match known {
            Some(row) => self.change(row.id, ChangePlugin { given: Some(given), paused: None }).await,
            None => self.add(by, NewPlugin { key: key.into(), given }).await,
        }
    }

    /// Goes on with a sign-in that somebody made elsewhere.
    async fn take_sign_in(
        &self,
        by: Uuid,
        key: &str,
        known: Option<Row>,
        manifest: &Manifest,
        moved: Moved,
    ) -> Result<Uuid> {
        let _changing = self.0.changing.lock().await;
        let is_secret = |name: &str| manifest.setting(name).is_some_and(|it| it.kind == SettingKind::Secret);
        let (entered, given): (Given, Given) = moved.given.into_iter().partition(|(name, _)| is_secret(name));
        let mut secrets = Secrets::default();
        entered.into_iter().chain(moved.kept).for_each(|(name, value)| secrets.put(&name, value.into()));
        let account = manifest.about.settings.iter().find_map(|setting| given.get(&setting.name)).cloned();
        let is_known = known.is_some();
        let id = known.as_ref().map_or_else(Uuid::now_v7, |row| row.id);
        let before = known.map(|row| row.given.0).unwrap_or_default();
        let given = Json(before.into_iter().chain(given).collect());
        let row = Row { id, built_in: Some(key.into()), given, account, ready: true, paused: false, code: None };
        match is_known {
            true => self.0.store.change(&row).await?,
            false => self.0.store.add(&row, by).await?,
        }
        self.keep_all(id, &secrets)?;
        self.put(row).await?;
        Ok(id)
    }

    /// Why one that was just added doesn't work, if that is so.
    async fn trouble_of(&self, id: Uuid) -> Option<String> {
        let looks = async {
            loop {
                match self.one(id).ok()?.state() {
                    PluginState::Working => return None,
                    PluginState::Trouble { why, .. } => return Some(why),
                    PluginState::Starting | PluginState::Unfinished => {}
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::time::timeout(STARTS_WITHIN, looks).await.unwrap_or_default()
    }

    async fn build(&self, by: Uuid, new: BuildPlugin) -> Result<Step> {
        let _changing = self.0.changing.lock().await;
        let manifest = program::read(new.code.clone(), self.0.only_public).await.map_err(PluginsError::Program)?;
        let known = match new.id {
            Some(id) => Some(self.one(id)?),
            None => None,
        };
        if known.as_ref().is_some_and(|known| known.row.built_in.is_some()) {
            return Err(PluginsError::Refused("This plugin comes with the hub and can't be changed".into()));
        }
        let mut row = known.as_ref().map(|known| known.row.clone()).unwrap_or_else(|| Row {
            id: Uuid::now_v7(),
            built_in: None,
            given: Json::default(),
            account: None,
            ready: false,
            paused: false,
            code: None,
        });
        row.code = Some(new.code.clone());
        // A setting that the new program does not have any more, or that means something else now.
        let kept = std::mem::take(&mut row.given.0);
        row.given.0 = kept.into_iter().filter(|(name, value)| fits(&manifest, name, value)).collect();
        let secrets = known.as_ref().map(|known| known.secrets.clone()).unwrap_or_default();
        let secrets = secrets.read().clone();
        let has = |name: &str| row.given.contains_key(name) || secrets.names().any(|known| known == name);
        row.ready &= manifest.missing(false, has).is_none();
        let mut to_keep = None;
        if !row.ready && manifest.missing(true, has).is_none() {
            let code: Arc<str> = new.code.as_str().into();
            // If this does not work, somebody has to look at the settings.
            if let Ok(Ok((ready, kept))) =
                self.set_up(row.clone(), &code, &manifest, Given::new(), secrets.clone()).await
            {
                (row, to_keep) = (ready, Some(kept));
            }
        }
        match known {
            Some(_) => self.0.store.change(&row).await?,
            None => self.0.store.add(&row, by).await?,
        }
        self.0.store.add_program(row.id, &new.code, new.why.trim()).await?;
        if let Some(kept) = to_keep {
            self.keep_all(row.id, &kept)?;
        }
        self.done(self.put(row).await?).await
    }

    async fn change(&self, id: Uuid, change: ChangePlugin) -> Result<Step> {
        let _changing = self.0.changing.lock().await;
        let known = self.one(id)?;
        let mut row = known.row.clone();
        if let Some(paused) = change.paused {
            row.paused = paused;
        }
        if let Some(given) = change.given {
            let manifest = known.manifest.clone().map_err(PluginsError::Program)?;
            let secrets = known.secrets.read().clone();
            match self.set_up(row, &known.code, &manifest, given, secrets).await? {
                Ok((done, kept)) => {
                    self.keep_all(id, &kept)?;
                    row = done;
                }
                Err(asks) => return Ok(asks),
            }
        }
        self.0.store.change(&row).await?;
        self.done(self.put(row).await?).await
    }

    async fn remove(&self, id: Uuid) -> Result<()> {
        let _changing = self.0.changing.lock().await;
        let known = self.one(id)?;
        known.stop.cancel();
        // It must not write anything after its things are gone.
        let _at_work = known.at_work.lock().await;
        known.tables.clear().await.map_err(|error| match error {
            tables::TableError::Wrong(why) => PluginsError::Refused(why),
            tables::TableError::Home(error) => error.into(),
        })?;
        self.0.store.remove(id).await?;
        self.0.added.write().retain(|added| added.row.id != id);
        for name in self.0.safe.names(&secret(id, "")) {
            self.0.safe.remove(&name)?;
        }
        self.tell();
        Ok(())
    }

    /// Takes what somebody entered and signs in with it. Nothing is written down before that worked.
    async fn set_up(
        &self,
        mut row: Row,
        code: &Arc<str>,
        manifest: &Manifest,
        given: Given,
        mut secrets: Secrets,
    ) -> Result<Result<(Row, Secrets), Step>> {
        let mut once = Map::new();
        for (name, value) in manifest.tidy(given).map_err(PluginsError::Refused)? {
            let Some(setting) = manifest.setting(&name) else { continue };
            match setting.kind {
                // Nobody can see what is kept there, so an empty one means that it stays.
                SettingKind::Secret if value.is_empty() => {}
                SettingKind::Secret => secrets.put(&name, value.into()),
                _ if setting.once => drop(once.insert(name, value.into())),
                _ if value.is_empty() => drop(row.given.remove(&name)),
                _ => drop(row.given.insert(name, value)),
            }
        }
        let has = |name: &str| {
            row.given.contains_key(name) || once.contains_key(name) || secrets.names().any(|known| known == name)
        };
        if let Some(missing) = manifest.missing(true, has) {
            let (setting, why) = (missing.name.clone(), format!("{} is missing", missing.label));
            return Ok(Err(Step::Asks { setting, why }));
        }
        let secrets = Arc::new(RwLock::new(secrets));
        if manifest.has.sign_in {
            let world = World {
                doors: manifest.doors(&self.0.clients, &row.given),
                secrets: secrets.clone(),
                settings: settings(&row.given).into_iter().chain(once).collect(),
                tables: None,
                log: Log::default(),
                zone: self.zone().await,
                keep: Arc::new(|_, _| Ok(())),
                works: Arc::new(|| {}),
            };
            let stop = self.0.stop.clone();
            match program::run(code.clone(), world, Task::SignIn, stop, Some(SIGN_IN_WITHIN)).await {
                Outcome::Done(account) => row.account = account.as_str().map(str::to_owned),
                Outcome::Asks { setting, why } => return Ok(Err(Step::Asks { setting, why })),
                Outcome::Refused { why, .. } => return Err(PluginsError::Refused(why)),
                Outcome::Stopped => return Err(PluginsError::Refused("The hub is shutting down".into())),
                Outcome::Broken(why) => {
                    let name = &manifest.about.name;
                    return Err(PluginsError::Refused(format!("{name} has an error in its program: {why}")));
                }
            }
        }
        row.ready = true;
        let mut secrets = secrets.read().clone();
        manifest.about.settings.iter().filter(|it| it.once).for_each(|setting| secrets.remove(&setting.name));
        Ok(Ok((row, secrets)))
    }

    /// Everything else that was kept for it is forgotten.
    fn keep_all(&self, id: Uuid, secrets: &Secrets) -> Result<()> {
        for (name, value) in secrets.all() {
            self.0.safe.put(&secret(id, name), value)?;
        }
        for name in self.0.safe.names(&secret(id, "")) {
            if !secrets.names().any(|known| secret(id, known) == name) {
                self.0.safe.remove(&name)?;
            }
        }
        Ok(())
    }

    async fn done(&self, added: Arc<Added>) -> Result<Step> {
        Ok(Step::Done { plugin: Box::new(self.describe(&added).await) })
    }

    fn home(&self) -> &Home {
        &self.0.home
    }

    pub async fn devices(&self) -> Result<Vec<Device>> {
        house::all(&self.0.home).await
    }

    pub async fn device(&self, id: Uuid) -> Result<Device> {
        house::one(&self.0.home, id).await.map(|(device, _)| device)
    }

    /// The floors and rooms of the home. The topics [`ROOMS`](hub_protocol::house::ROOMS) and
    /// [`FLOORS`](hub_protocol::house::FLOORS) say when they are different, and that of the entities when one has another name.
    pub async fn layout(&self) -> Result<Layout> {
        layout::all(&self.0.home).await
    }

    /// The same for the smart home, and which device is where.
    pub async fn rooms(&self) -> Result<Rooms> {
        layout::rooms(&self.0.home).await
    }

    async fn change_device(&self, id: Uuid, change: ChangeDevice, may_add_rooms: bool) -> Result<Device> {
        let (device, seen) = house::one(&self.0.home, id).await?;
        // Which appliances there are and what they are called is up to the hub.
        if let Some(name) = change.name.as_ref().filter(|_| device.plugin == OWN && !device.is_appliance()) {
            // There, rules know it by its name.
            self.0.own.ask::<Value>(&Ask::Rename { row: key(&seen), name: name.clone() }).await?;
        }
        let changed = house::change(&self.0.home, id, change, may_add_rooms).await?;
        self.0.own.changes.add(device.plugin, [&key(&seen)]);
        self.0.own.changes.look();
        Ok(changed)
    }

    /// Adds a lamp or something else that isn't smart itself, and says which devices work it.
    async fn add_appliance(&self, new: NewAppliance) -> Result<Device> {
        let added = appliances::add(&self.0.home, new).await?;
        self.0.own.changes.look();
        Ok(added)
    }

    async fn change_appliance(&self, id: Uuid, change: ChangeAppliance) -> Result<Device> {
        let changed = appliances::change(&self.0.home, id, change).await?;
        self.0.own.changes.look();
        Ok(changed)
    }

    async fn remove_appliance(&self, id: Uuid) -> Result<()> {
        appliances::remove(&self.0.home, id).await?;
        self.0.own.changes.look();
        Ok(())
    }

    /// The keys of all [`OldAppliance`]s that were ever imported, also of those that somebody has removed since.
    pub async fn known_old_appliances(&self) -> Result<HashSet<String>> {
        old_appliances::known(&self.0.home).await
    }

    /// Lamps and appliances that come along with an import. Each is there once the first of its parts has connected.
    pub async fn add_old_appliances(&self, all: &[OldAppliance]) -> Result<()> {
        old_appliances::add(&self.0.home, all).await?;
        self.0.own.changes.look();
        Ok(())
    }

    /// Lets a device do something. Returns when the other side has taken it, and how it is afterwards is heard of as
    /// always. What needs care has to be `confirmed` by a person.
    pub async fn use_device(&self, id: Uuid, command: Command, confirmed: bool) -> Result<()> {
        let (device, seen) = house::one(&self.0.home, id).await?;
        let command = command.check(&device).map_err(PluginsError::Refused)?;
        if device.needs_care(&command) && !confirmed {
            let (does, name) = (command.does(), &device.name);
            return Err(PluginsError::Refused(format!("Someone has to confirm “{does}” for {name}")));
        }
        if device.plugin == OWN {
            self.0.own.ask::<Value>(&Ask::Do { row: key(&seen), command }).await?;
        } else if [AUTOMATIC, LATER].contains(&&*command.name) {
            self.0.own.ask::<Value>(&Ask::Do { row: Guest::key(id), command }).await?;
        } else {
            self.control(&device, seen, &command).await?;
            // Without a smart home, no automation wants anything else.
            let _ = self.0.own.ask::<Value>(&Ask::ByHand { device: id, command }).await;
        }
        Ok(())
    }

    /// Has the plugin of a device do something with it.
    async fn control(&self, device: &Device, seen: Value, Command { name, to }: &Command) -> Result<()> {
        let added = self.one(device.plugin)?;
        let turn = self.0.turns.take(device.id, name);
        let _at_work = turn.device.at_work.lock().await;
        // Whoever presses + five times wants the last of the five, and services lock out those who ask too often.
        if !to.is_null() && !turn.is_newest() {
            return Ok(());
        }
        self.run(&added, Task::Control { device: seen, command: name.clone(), to: to.clone() }).await?;
        Ok(())
    }

    /// Everything that a device says about itself, if the smart home knows it. Whoever has asked hears of the topic
    /// [`inside_topic`](hub_protocol::house::inside_topic) once, when something is different.
    pub async fn inside(&self, id: Uuid) -> Result<Inside> {
        let device = self.known_device(id).await?;
        // First, so that nothing is missed in between.
        self.0.own.looks_at(id, device);
        self.0.own.ask(&Ask::Look { device }).await
    }

    /// The Thread network with everyone in it. Whoever has asked hears of the topic
    /// [`NETWORK`](hub_protocol::house::NETWORK) once, when something is different. Somebody who only wants to `peek` doesn't,
    /// and the devices aren't asked anything for that.
    pub async fn thread_network(&self, peek: bool) -> Result<ThreadNetwork> {
        if !peek {
            // First, so that nothing is missed in between.
            self.0.own.looks_at_network.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.0.own.ask(&Ask::Network { peek }).await
    }

    /// What one value of such a device was over a time.
    pub async fn graph(&self, id: Uuid, graph: AskGraph) -> Result<Graph> {
        let device = self.known_device(id).await?;
        self.0.own.ask(&Ask::Graph { device, graph }).await
    }

    /// Something about automations, for `hub-rules`. Everybody else has a function of their own here.
    pub async fn ask_smart_home<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T> {
        self.0.own.ask(ask).await
    }

    pub fn is_smart_home_there(&self) -> bool {
        self.0.own.is_connected()
    }

    /// Where the smart home has its files. Only the hub can read them.
    pub fn smart_home_folder(&self) -> &Path {
        self.0.own.folder()
    }

    /// What the smart home says about automations from now on.
    pub fn from_rules(&self) -> broadcast::Receiver<FromRules> {
        self.0.own.from_rules.subscribe()
    }

    /// The devices that automations can use, by the keys that they have in the smart home.
    pub async fn devices_by_key(&self) -> Result<HashMap<String, (Uuid, String)>> {
        house::by_key(&self.0.home).await
    }

    /// The device that somebody adds right now, or that was the last one. The topic [`ADDING`](hub_protocol::house::ADDING)
    /// says when it is different.
    pub fn adding(&self) -> Option<Adding> {
        self.0.own.adding()
    }

    /// Begins to add the device with this code.
    pub async fn add_device(&self, new: AddDevice) -> Result<Adding> {
        self.0.own.ask(&Ask::Add { new }).await
    }

    pub async fn stop_adding(&self) -> Result<()> {
        self.0.own.ask::<Value>(&Ask::StopAdding).await.map(drop)
    }

    /// What the app next to the new device has to do over Bluetooth, as soon as there is something.
    pub async fn air_tasks(&self, adding: Uuid, from: u64) -> Result<AirTasks> {
        self.0.own.ask(&Ask::Air { adding, from }).await
    }

    /// What it has heard there.
    pub async fn air_heard(&self, adding: Uuid, report: AirReport) -> Result<()> {
        self.0.own.ask::<Value>(&Ask::Heard { adding, report }).await.map(drop)
    }

    /// The TVs and speakers in the network that aren't in the smart home yet. The topic
    /// [`NEARBY`](hub_protocol::house::NEARBY) says when there are others. If somebody `looks`, they are asked right now.
    pub async fn nearby(&self, looks: bool) -> Result<Vec<Nearby>> {
        // Only whoever looks for one wants to hear why there is none.
        if !looks && !self.0.own.is_connected() {
            return Ok(Vec::new());
        }
        self.0.own.ask(&Ask::Nearby { looks }).await
    }

    pub async fn change_nearby(&self, change: ChangeNearby) -> Result<()> {
        let ChangeNearby { id: which, dismissed } = change;
        self.0.own.ask::<Value>(&Ask::DismissNearby { which, dismissed }).await.map(drop)
    }

    pub async fn add_nearby(&self, new: AddNearby) -> Result<AddedNearby> {
        self.0.own.ask(&Ask::AddNearby { which: new.id }).await
    }

    /// How it stands with other apps that use what is in the hub, such as Apple Home. The topic
    /// [`OTHER_APPS`](hub_protocol::house::OTHER_APPS) says when that is different.
    pub async fn other_apps(&self, change: ChangeOtherApps) -> Result<OtherApps> {
        house::show_in_other_apps(&self.0.home, &change.show, true).await?;
        house::show_in_other_apps(&self.0.home, &change.hide, false).await?;
        if !change.show.is_empty() || !change.hide.is_empty() {
            self.0.own.changes.look();
            self.0.own.say_other_apps();
        }
        let change = ChangeOtherApps { show: Vec::new(), hide: Vec::new(), ..change };
        let devices = house::in_other_apps(&self.0.home).await?.into_iter().map(|(id, _)| id).collect();
        if change == ChangeOtherApps::default() && !self.0.own.is_connected() {
            let problem = Some(LineError::Gone.to_string());
            return Ok(OtherApps { devices, problem, ..OtherApps::default() });
        }
        let OtherAppsNow { now, .. } = self.0.own.ask(&Ask::OtherApps { change }).await?;
        Ok(OtherApps { devices, ..now })
    }

    /// Has a TV or speaker play something of the hub, or stop that. Returns when it plays.
    pub async fn play(&self, id: Uuid, medium: Option<Medium>) -> Result<()> {
        let device = self.own_device(id).await?;
        self.0.own.ask(&Ask::Play { device, medium }).await
    }

    /// Has a device forget this home. One of a plugin goes when its own system says so.
    pub async fn remove_device(&self, id: Uuid) -> Result<Removed> {
        let device = self.own_device(id).await?;
        self.0.own.ask(&Ask::Remove { device }).await
    }

    /// A code with which another app can add a device as well.
    pub async fn invite(&self, id: Uuid) -> Result<Invitation> {
        let device = self.own_device(id).await?;
        self.0.own.ask(&Ask::Invite { device }).await
    }

    /// Which one it is in the smart home, if it talks with that one itself.
    async fn own_device(&self, id: Uuid) -> Result<Uuid> {
        let (device, _) = house::one(&self.0.home, id).await?;
        device.details.inside.filter(|_| device.is_direct()).ok_or(PluginsError::NotFound)
    }

    /// Which one it is in the smart home, wherever it comes from.
    async fn known_device(&self, id: Uuid) -> Result<Uuid> {
        house::one(&self.0.home, id).await?.0.details.inside.ok_or(PluginsError::NotFound)
    }

    /// Whether somebody has to confirm this, if the device can do it at all.
    pub async fn check(&self, id: Uuid, command: &Command) -> Result<bool> {
        let (device, _) = house::one(&self.0.home, id).await?;
        let command = command.clone().check(&device).map_err(PluginsError::Refused)?;
        Ok(device.needs_care(&command))
    }

    /// What plugins can do for the AI besides devices, without those that are off.
    pub fn abilities(&self) -> Vec<Ability> {
        let on = self.added().into_iter().filter(|added| added.row.ready && !added.row.paused);
        on.filter_map(|added| {
            let manifest = added.manifest.as_ref().ok()?;
            Some(Ability {
                plugin: added.row.id,
                name: manifest.about.name.clone(),
                actions: manifest.actions.clone(),
                reaches: manifest.about.reaches.clone(),
                tables: manifest.tables.iter().map(|(name, table)| (name.clone(), table.about.clone())).collect(),
            })
        })
        .collect()
    }

    /// Whether anything is there at all.
    pub fn is_empty(&self) -> bool {
        self.0.added.read().is_empty() && !self.0.own.has_devices()
    }

    /// Does one of the actions of a plugin. Whoever calls this has made sure that it may.
    pub async fn act(&self, plugin: Uuid, action: &str, input: Value) -> Result<Value> {
        let added = self.one(plugin)?;
        let knows = added.manifest.as_ref().is_ok_and(|manifest| manifest.actions.contains_key(action));
        if !knows {
            return Err(PluginsError::NotFound);
        }
        self.run(&added, Task::Act { action: action.into(), input }).await
    }
}

impl Added {
    fn state(&self) -> PluginState {
        self.state.read().clone()
    }
}

/// What whoever brought a device calls it.
fn key(seen: &Value) -> String {
    seen["key"].as_str().unwrap_or_default().to_owned()
}

fn settings(given: &Given) -> Map<String, Value> {
    given.iter().map(|(name, value)| (name.clone(), value.as_str().into())).collect()
}

fn fits(manifest: &Manifest, name: &str, value: &str) -> bool {
    manifest.setting(name).is_some_and(|setting| setting.kind != SettingKind::Secret && !setting.once)
        && manifest.tidy([(name.to_owned(), value.to_owned())].into()).is_ok()
}
