//! The hub's own smart home: devices that it talks with itself, without another system in between.
//!
//! That part is a program next to the hub, see `hub-house`. Here is what connects the two. Its devices are in the same
//! table as those that plugins bring, so whatever works with devices works with these.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use hub_home::Home;
use hub_house_line::{Ask, Line, LineError, News, Row, call};
use hub_live::{Live, To};
use hub_protocol::house::{ADDING, Adding, Command, DeviceKind, NEARBY, NETWORK, OTHER_APPS, OWN, inside_topic};
use parking_lot::{Mutex, RwLock};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::{
    sync::{broadcast, mpsc},
    time::sleep,
};
use uuid::Uuid;

use crate::{
    PluginsError, Result, house,
    lent::Changes,
    tables::{self, TableError, Tables},
};

/// Between two calls to a smart home that isn't running.
const PAUSE: Duration = Duration::from_secs(2);
/// So long, a smart home can be gone before its devices are. It is back sooner after an update.
const GRACE: Duration = Duration::from_secs(15);

/// What the smart home says about automations. `hub-rules` does something with it.
#[derive(Debug, Clone, PartialEq)]
pub enum FromRules {
    /// The smart home is there, and may not know which automations there are.
    Connected,
    /// It is gone, so nobody knows what they are doing.
    Lost,
    /// Something is new in what these files are doing.
    New {
        files: Vec<String>,
    },
    Message {
        file: String,
        whom: String,
        words: String,
    },
}

pub(crate) struct Own {
    folder: PathBuf,
    home: Home,
    live: Live,
    pub tables: Tables,
    /// What is different about the devices of plugins.
    pub changes: Arc<Changes>,
    line: RwLock<Option<Line>>,
    /// Who is looked at, by the ids of the smart home, and what they are called here. Each is told of once. Whoever
    /// still looks then asks again.
    looked_at: Mutex<HashMap<Uuid, Vec<Uuid>>>,
    /// The same for the Thread network.
    pub looks_at_network: AtomicBool,
    has_devices: AtomicBool,
    /// The device that is being added, or that was the last one.
    adding: Mutex<Option<Adding>>,
    pub from_rules: broadcast::Sender<FromRules>,
}

impl From<LineError> for PluginsError {
    fn from(error: LineError) -> Self {
        Self::Refused(error.to_string())
    }
}

impl Own {
    pub fn new(folder: PathBuf, home: Home, live: Live) -> Self {
        let changes = Arc::<Changes>::default();
        let tables = Tables::new(home.clone(), OWN, Default::default(), changes.clone());
        Self {
            folder,
            home,
            live,
            tables,
            changes,
            line: RwLock::default(),
            looked_at: Mutex::default(),
            looks_at_network: AtomicBool::default(),
            has_devices: AtomicBool::default(),
            adding: Mutex::default(),
            from_rules: broadcast::channel(256).0,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.line.read().is_some()
    }

    pub async fn ask<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T> {
        let line = self.line.read().clone().ok_or(LineError::Gone)?;
        Ok(line.ask(ask).await?)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn adding(&self) -> Option<Adding> {
        self.adding.lock().clone()
    }

    /// Something is different about the other apps that use what is in the hub, or about what they see.
    pub fn say_other_apps(&self) {
        self.live.tell(To::Everyone, OTHER_APPS);
    }

    pub fn has_devices(&self) -> bool {
        self.has_devices.load(Ordering::Relaxed)
    }

    /// Whoever looks at `id`, which is `inside` in the smart home, wants to hear once when something about it is new.
    pub fn looks_at(&self, id: Uuid, inside: Uuid) {
        let mut looked_at = self.looked_at.lock();
        let ids = looked_at.entry(inside).or_default();
        if !ids.contains(&id) {
            ids.push(id);
        }
    }

    /// Keeps what the hub knows of the devices up to date, for as long as it runs.
    /// `first` is what a smart home that has just started has to hear besides that, and `wish` does what an automation
    /// wants from the device of a plugin.
    pub async fn keep_up(&self, first: impl Fn() -> Option<Ask>, wish: impl Fn(u64, Uuid, Command)) {
        while let Err(error) = self.tables.open().await {
            tracing::warn!("The devices of the smart home cannot be opened: {error}");
            sleep(PAUSE).await;
        }
        self.count().await;
        let mut is_lost = false;
        loop {
            let away = tokio::time::Instant::now();
            let (line, news) = loop {
                match call(&self.folder).await {
                    Ok(there) => break there,
                    Err(error) if !is_lost && away.elapsed() > GRACE => {
                        tracing::debug!(%error, "The smart home isn't running");
                        is_lost = self.tables.lose_touch().await.is_ok();
                    }
                    Err(_) => {}
                }
                sleep(PAUSE).await;
            };
            *self.line.write() = Some(line.clone());
            let _ = self.from_rules.send(FromRules::Connected);
            is_lost = false;
            let first = async {
                if let Some(first) = first() {
                    let _ = line.ask::<Value>(&first).await;
                }
                std::future::pending::<()>().await;
            };
            tokio::select! {
                () = self.hear(news, &wish) => {}
                () = first => {}
                Err(error) = async { line.ask::<Value>(&Ask::Follow).await.map(drop) } => {
                    tracing::warn!(%error, "The smart home doesn't say how its devices are");
                }
            }
            *self.line.write() = None;
            let _ = self.from_rules.send(FromRules::Lost);
            sleep(PAUSE).await;
        }
    }

    async fn count(&self) {
        let sizes = self.tables.sizes().await;
        self.has_devices.store(sizes.get(tables::DEVICES).is_some_and(|devices| *devices > 0), Ordering::Relaxed);
    }

    async fn hear(&self, mut news: mpsc::UnboundedReceiver<News>, wish: &impl Fn(u64, Uuid, Command)) {
        let mut is_first = true;
        while let Some(one) = news.recv().await {
            if let News::All { rows } = &one
                && std::mem::take(&mut is_first)
            {
                tracing::info!(devices = rows.len(), "The smart home is connected");
                // Until now, nobody could say whether the home has a Thread network.
                self.live.tell(To::Everyone, NETWORK);
            }
            let done = match one {
                News::All { rows } => self.tables.replace(tables::DEVICES, as_rows(rows)).await,
                News::Changed { rows } => self.tables.save(tables::DEVICES, as_rows(rows)).await,
                News::Gone { keys } => {
                    self.tables.remove(tables::DEVICES, keys.into_iter().map(Value::String).collect()).await
                }
                News::Said { device } => {
                    for id in self.looked_at.lock().remove(&device).unwrap_or_default() {
                        self.live.tell(To::Everyone, &inside_topic(id));
                    }
                    Ok(())
                }
                News::Network => {
                    if self.looks_at_network.swap(false, Ordering::Relaxed) {
                        self.live.tell(To::Everyone, NETWORK);
                    }
                    Ok(())
                }
                News::Adding { adding } => {
                    if std::mem::replace(&mut *self.adding.lock(), adding.clone()) != adding {
                        self.live.tell(To::Everyone, ADDING);
                    }
                    Ok(())
                }
                News::Nearby => {
                    self.live.tell(To::Everyone, NEARBY);
                    Ok(())
                }
                News::OtherApps => {
                    self.say_other_apps();
                    Ok(())
                }
                News::Rules { files } => {
                    let _ = self.from_rules.send(FromRules::New { files });
                    Ok(())
                }
                News::Message { file, whom, words } => {
                    let _ = self.from_rules.send(FromRules::Message { file, whom, words });
                    Ok(())
                }
                News::Wish { wish: number, device, command } => {
                    wish(number, device, command);
                    Ok(())
                }
                News::Guests { guests } => {
                    if let Err(error) = house::keep(&self.home, &guests).await {
                        tracing::warn!("What the smart home knows about devices of plugins isn't kept: {error}");
                    }
                    Ok(())
                }
                News::Other => Ok(()),
            };
            match done {
                Ok(()) => self.count().await,
                Err(TableError::Wrong(why)) => tracing::error!("A device of the smart home doesn't fit: {why}"),
                // It is written the next time, see `Tables::catch_up`.
                Err(TableError::Home(error)) => tracing::warn!("The devices are not written down yet: {error}"),
            }
        }
    }
}

/// As plugins say it. What a device doesn't have (any more) is null.
fn as_rows(rows: Vec<Row>) -> Vec<Map<String, Value>> {
    let as_row = |row: Row| {
        // A number that an automation goes by is on its page. Few people look for it next to their lamps.
        let is_minor = row.kind == DeviceKind::Setting && row.target.is_some();
        let Ok(Value::Object(mut row)) = serde_json::to_value(row) else { return Map::new() };
        row.insert("minor".into(), is_minor.into());
        for (column, _) in tables::OF_A_DEVICE {
            row.entry(*column).or_insert(Value::Null);
        }
        row
    };
    rows.into_iter().map(as_row).collect()
}
