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

mod for_home;
mod house;
mod manifest;
mod noticing;
mod outside;
mod program;
mod routes;
mod store;
mod tables;
mod work;

use std::{
    collections::BTreeMap,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use hub_home::{Home, HomeError};
use hub_live::{Live, To};
use hub_protocol::{
    house::{ChangeDevice, Command, Device, HOUSE},
    plugins::{
        About, ActionAbout, BuildPlugin, ChangePlugin, Given, NewPlugin, Offer, PLUGINS, Plugin, PluginProgram,
        PluginState, Plugins as List, SettingKind, Step,
    },
};
use hub_safe::Safe;
use jiff::tz::TimeZone;
use serde_json::{Map, Value};
use sqlx::{PgPool, types::Json};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use manifest::Manifest;
use outside::{Clients, Secrets};
use program::{Log, Outcome, SharedSecrets, Task, World};
pub use routes::router;
use store::{Row, Store};
use tables::Tables;

/// What nobody looks for, and what changes with every click on a lamp.
const NOT_FOUND: &[&str] = &[
    "key",
    "state",
    "is_on",
    "level",
    "value",
    "unit",
    "target",
    "mode",
    "details",
    "can",
    "careful",
    "reachable",
    "minor",
    "hidden",
    "changed_at",
    "their_name",
    "their_room",
    "missing_since",
];

/// How to write a plugin, for the AI.
pub const GUIDE: &str = include_str!("guide.md");

/// The plugins that come with the hub.
const BUILT_IN: &[(&str, &str)] = &[("home-assistant", include_str!("home_assistant.js"))];

/// Somebody waits for these.
const SIGN_IN_WITHIN: Duration = Duration::from_secs(60);
const DO_WITHIN: Duration = Duration::from_secs(20);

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

struct Inner {
    store: Store,
    safe: Safe,
    home: Home,
    live: Live,
    clients: Clients,
    only_public: bool,
    built_in: BTreeMap<&'static str, (Arc<str>, Arc<Manifest>)>,
    /// The oldest first.
    added: RwLock<Vec<Arc<Added>>>,
    /// Two changes at the same time would get in each other's way.
    changing: Mutex<()>,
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
    /// `only_public` is false in tests, which run the services of others on the same computer.
    pub async fn open(pool: PgPool, safe: Safe, home: Home, live: Live, only_public: bool) -> anyhow::Result<Self> {
        sqlx::migrate!().run(&pool).await?;
        tables::furnish_house(&home, &mut *home.connection().await?).await?;
        home.leave_out_of_search(&[(HOUSE, NOT_FOUND)]).await?;
        let mut built_in = BTreeMap::new();
        for (key, code) in BUILT_IN {
            let manifest = program::read((*code).to_owned(), only_public).await;
            let manifest = manifest.map_err(|why| anyhow::anyhow!("The plugin {key} is broken: {why}"))?;
            built_in.insert(*key, (Arc::from(*code), Arc::new(manifest)));
        }
        let plugins = Self(Arc::new(Inner {
            store: Store(pool),
            safe,
            home,
            live,
            clients: Clients::new(only_public)?,
            only_public,
            built_in,
            added: RwLock::default(),
            changing: Mutex::default(),
            stop: CancellationToken::new(),
        }));
        for row in plugins.0.store.all().await? {
            let added = plugins.prepare(row, Arc::default()).await?;
            plugins.0.added.write().unwrap_or_else(PoisonError::into_inner).push(added);
        }
        Ok(plugins)
    }

    /// Lets all of them work, until [`stop`](Self::stop).
    pub fn start(&self) {
        self.added().into_iter().for_each(|added| self.set_to_work(added));
    }

    pub async fn stop(&self) {
        self.0.stop.cancel();
        for added in self.added() {
            let _ = tokio::time::timeout(Duration::from_secs(3), added.at_work.lock()).await;
        }
    }

    fn added(&self) -> Vec<Arc<Added>> {
        self.0.added.read().unwrap_or_else(PoisonError::into_inner).clone()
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
            tables: Arc::new(Tables::new(self.0.home.clone(), row.id, own)),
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
            let mut all = self.0.added.write().unwrap_or_else(PoisonError::into_inner);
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
            Outcome::Refused(why) | Outcome::Asks { why, .. } => Err(PluginsError::Refused(why)),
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
        let secrets = added.secrets.read().unwrap_or_else(PoisonError::into_inner).names().map(str::to_owned).collect();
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
        let secrets = secrets.read().unwrap_or_else(PoisonError::into_inner).clone();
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
            let secrets = known.secrets.read().unwrap_or_else(PoisonError::into_inner).clone();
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
        self.0.added.write().unwrap_or_else(PoisonError::into_inner).retain(|added| added.row.id != id);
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
                Outcome::Refused(why) => return Err(PluginsError::Refused(why)),
                Outcome::Stopped => return Err(PluginsError::Refused("The hub is shutting down".into())),
                Outcome::Broken(why) => {
                    let name = &manifest.about.name;
                    return Err(PluginsError::Refused(format!("{name} has an error in its program: {why}")));
                }
            }
        }
        row.ready = true;
        let mut secrets = secrets.read().unwrap_or_else(PoisonError::into_inner).clone();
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

    pub async fn devices(&self) -> Result<Vec<Device>> {
        house::all(&self.0.home).await
    }

    async fn change_device(&self, id: Uuid, change: ChangeDevice) -> Result<Device> {
        house::change(&self.0.home, id, change).await
    }

    /// Lets a device do something. Returns when the other side has taken it, and how it is afterwards is heard of as
    /// always. What needs care has to be `confirmed` by a person.
    pub async fn use_device(&self, id: Uuid, command: Command, confirmed: bool) -> Result<()> {
        let (device, seen) = house::one(&self.0.home, id).await?;
        let command = command.check(&device).map_err(PluginsError::Refused)?;
        if device.needs_care(&command.name) && !confirmed {
            let (does, name) = (&command.name, &device.name);
            return Err(PluginsError::Refused(format!("Someone has to confirm “{does}” for {name}")));
        }
        let added = self.one(device.plugin)?;
        self.run(&added, Task::Control { device: seen, command: command.name, to: command.to }).await?;
        Ok(())
    }

    /// Whether somebody has to confirm this, if the device can do it at all.
    pub async fn check(&self, id: Uuid, command: &Command) -> Result<bool> {
        let (device, _) = house::one(&self.0.home, id).await?;
        let command = command.clone().check(&device).map_err(PluginsError::Refused)?;
        Ok(device.needs_care(&command.name))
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
        self.0.added.read().unwrap_or_else(PoisonError::into_inner).is_empty()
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
        self.state.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

fn settings(given: &Given) -> Map<String, Value> {
    given.iter().map(|(name, value)| (name.clone(), value.as_str().into())).collect()
}

fn fits(manifest: &Manifest, name: &str, value: &str) -> bool {
    manifest.setting(name).is_some_and(|setting| setting.kind != SettingKind::Secret && !setting.once)
        && manifest.tidy([(name.to_owned(), value.to_owned())].into()).is_ok()
}
