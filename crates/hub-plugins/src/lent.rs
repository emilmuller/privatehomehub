//! What the smart home gets to know from the hub: how the devices of plugins are, so that automations can use them, and
//! which appliances there are. When an automation wants something from a device of a plugin, it asks here.

use std::{
    collections::{BTreeSet, HashMap},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use hub_house_line::{Appliance, Ask, Guest, InOtherApps};
use hub_protocol::house::{Command, OWN};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::{
    sync::{Notify, broadcast, broadcast::error::RecvError},
    time::{sleep, timeout},
};
use uuid::Uuid;

use crate::{
    FromRules, Plugins, PluginsError, Result, appliances,
    house::{self, Keys},
};

/// One change rarely comes alone. An automation that waits for a button doesn't notice this.
const TOGETHER: Duration = Duration::from_millis(20);
/// After something went wrong.
const PAUSE: Duration = Duration::from_secs(5);
/// Now and then all of them are looked at, because the assistant can change a name in the database as well.
const LOOK_AGAIN: Duration = Duration::from_secs(300);

/// What the smart home was told.
type Told = HashMap<Uuid, Guest>;

/// Which devices of plugins are different from what the smart home was told.
#[derive(Default)]
pub struct Changes {
    /// `None` if it could be any.
    keys: Mutex<Option<Keys>>,
    /// More than how they are, such as what they are made of or who sees them.
    more: AtomicBool,
    news: Notify,
}

impl Changes {
    pub fn add<'a>(&self, plugin: Uuid, keys: impl IntoIterator<Item = &'a String>) {
        if plugin == OWN {
            return;
        }
        if let Some(known) = &mut *self.keys.lock() {
            known.extend(keys.into_iter().map(|key| (plugin, key.clone())));
        }
        self.news.notify_one();
    }

    pub fn is_unclear(&self) {
        *self.keys.lock() = None;
        self.look();
    }

    /// Something else may be different, such as the appliances.
    pub fn look(&self) {
        self.more.store(true, Ordering::Relaxed);
        self.news.notify_one();
    }

    /// Ends when something is different. `None` if it could be anything. Then, or if it says so, it isn't only how they are.
    async fn next(&self) -> (Option<Keys>, bool) {
        if timeout(LOOK_AGAIN, self.news.notified()).await.is_err() {
            return (None, true);
        }
        sleep(TOGETHER).await;
        let more = self.more.swap(false, Ordering::Relaxed);
        (self.take(), more)
    }

    fn take(&self) -> Option<Keys> {
        self.keys.lock().replace(BTreeSet::new())
    }
}

impl Plugins {
    /// Tells the smart home about the devices of plugins, whenever something about them is different.
    pub(crate) async fn lend_devices(&self) {
        let mut connection = self.from_rules();
        loop {
            if self.is_smart_home_there() {
                tokio::select! {
                    Err(error) = self.lend() => {
                        tracing::debug!(%error, "The smart home doesn't take the devices of plugins");
                        sleep(PAUSE).await;
                        continue;
                    }
                    () = lost(&mut connection) => {}
                }
            }
            // Until it is there again.
            while !self.is_smart_home_there() {
                match connection.recv().await {
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return std::future::pending().await,
                }
            }
        }
    }

    async fn lend(&self) -> Result<()> {
        let changes = &self.0.own.changes;
        // Before looking, so that nothing is missed in between.
        changes.take();
        let mut told = self.lend_all().await?;
        let (mut appliances, mut elsewhere, mut more) = (None, None, true);
        loop {
            if more {
                // After the devices that they are made of.
                appliances = self.tell_appliances(appliances).await?;
                elsewhere = self.tell_what_other_apps_see(elsewhere).await?;
            }
            let which;
            (which, more) = changes.next().await;
            let now = house::guests(&self.0.home, which.as_ref(), |id| self.name_of(id)).await?;
            let is_there = |id: &Uuid| now.iter().any(|guest| guest.id == *id);
            if which.is_none() && !told.keys().all(is_there) {
                // One is gone for good.
                told = self.lend_all().await?;
                more = true;
                continue;
            }
            let new: Vec<Guest> = now.into_iter().filter(|guest| told.get(&guest.id) != Some(guest)).collect();
            if !new.is_empty() {
                told.extend(new.iter().map(|guest| (guest.id, guest.clone())));
                self.tell_smart_home(new, false).await?;
            }
        }
    }

    /// Returns what the smart home knows now. For a moment during an update, it can be one that doesn't know what they are.
    async fn tell_appliances(&self, known: Option<Vec<Appliance>>) -> Result<Option<Vec<Appliance>>> {
        let appliances = appliances::all(&self.0.home).await?;
        if known.as_ref() != Some(&appliances) {
            let ask = Ask::Appliances { appliances: appliances.clone() };
            if let Err(error) = self.ask_smart_home::<Value>(&ask).await {
                tracing::debug!(%error, "The smart home doesn't take the appliances");
                return Ok(None);
            }
        }
        Ok(Some(appliances))
    }

    /// Returns what the smart home knows now, as above.
    async fn tell_what_other_apps_see(&self, known: Option<Vec<InOtherApps>>) -> Result<Option<Vec<InOtherApps>>> {
        let rows: Vec<_> = house::in_other_apps(&self.0.home).await?.into_iter().map(|(_, one)| one).collect();
        if known.as_ref() != Some(&rows)
            && let Err(error) = self.ask_smart_home::<Value>(&Ask::InOtherApps { rows: rows.clone() }).await
        {
            tracing::debug!(%error, "The smart home doesn't take what other apps see");
            return Ok(None);
        }
        Ok(Some(rows))
    }

    async fn lend_all(&self) -> Result<Told> {
        let guests = house::guests(&self.0.home, None, |id| self.name_of(id)).await?;
        let told = guests.iter().map(|guest| (guest.id, guest.clone())).collect();
        self.tell_smart_home(guests, true).await?;
        Ok(told)
    }

    async fn tell_smart_home(&self, guests: Vec<Guest>, all: bool) -> Result<()> {
        self.ask_smart_home::<Value>(&Ask::Guests { guests, all }).await.map(drop)
    }

    fn name_of(&self, plugin: Uuid) -> Option<String> {
        Some(self.one(plugin).ok()?.manifest.as_ref().ok()?.about.name.clone())
    }

    /// Does what an automation wants from a device, and says how it went.
    pub(crate) fn grant(&self, wish: u64, id: Uuid, command: Command) {
        let plugins = self.clone();
        tokio::spawn(async move {
            let done = async {
                let (device, seen) = house::one(&plugins.0.home, id).await?;
                let command = command.check(&device).map_err(PluginsError::Refused)?;
                if device.needs_care(&command) {
                    let (does, name) = (&command.name, &device.name);
                    return Err(PluginsError::Refused(format!("Someone has to confirm “{does}” for {name}")));
                }
                plugins.control(&device, seen, &command).await
            };
            let problem = done.await.err().map(|error| error.to_string());
            let _ = plugins.ask_smart_home::<Value>(&Ask::Did { wish, problem }).await;
        });
    }
}

async fn lost(connection: &mut broadcast::Receiver<FromRules>) {
    loop {
        match connection.recv().await {
            Ok(FromRules::Lost) | Err(RecvError::Closed) => return,
            Ok(_) | Err(RecvError::Lagged(_)) => {}
        }
    }
}
