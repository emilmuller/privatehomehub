//! New software for the devices of the hub's own smart home. The hub looks for it once a day and gets the file, and the
//! smart home gives it to the device.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use hub_firmware::{FirmwareError, Register, Version};
use hub_home::{Entry, Journal};
use hub_house_line::{Ask, Offer, Software};
use hub_protocol::house::NewFirmware;
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::time::sleep;
use uuid::Uuid;

use crate::{Plugins, PluginsError, Result, house};

/// How often the hub looks for updates if nothing has changed.
const EVERY: SignedDuration = SignedDuration::from_hours(24);
/// A new device is noticed after this time at the latest.
const NOTICES: Duration = Duration::from_secs(5 * 60);
/// Nobody waits for it, so everything else comes first after a start.
const FIRST: Duration = Duration::from_secs(60);
const REGISTER: &str = "Connectivity Standards Alliance";

impl From<FirmwareError> for PluginsError {
    fn from(error: FirmwareError) -> Self {
        Self::Refused(error.to_string())
    }
}

/// What the hub needs to look for new software.
pub(crate) struct Makers {
    register: Register,
    journal: Journal,
    /// Where a file is until the smart home has read it.
    folder: PathBuf,
    /// What was found the last time, and for which software.
    found: Mutex<Option<Found>>,
}

struct Found {
    software: Vec<Software>,
    offers: Vec<Offer>,
    checked: Timestamp,
}

impl Makers {
    pub fn new(register: Register, journal: Journal, folder: PathBuf) -> Self {
        Self { register, journal, folder, found: Mutex::default() }
    }

    /// What a smart home that has just started has to hear.
    pub fn known(&self) -> Option<Ask> {
        let found = self.found.lock();
        found.as_ref().map(|found| Ask::Offer { offers: found.offers.clone(), checked: found.checked })
    }

    /// Whether there may be something new to find for this software.
    fn is_due(&self, software: &[Software]) -> bool {
        let found = self.found.lock();
        let is_new =
            |found: &Found| found.software == software && Timestamp::now().duration_since(found.checked) < EVERY;
        !software.is_empty() && !found.as_ref().is_some_and(is_new)
    }

    /// The newest versions for this software. Each product is only asked for once.
    async fn look(&self, software: &[Software]) -> Result<Vec<Offer>, FirmwareError> {
        let mut known: BTreeMap<((u16, u16), u32), Option<Version>> = BTreeMap::new();
        let mut offers = Vec::new();
        for one in software {
            let key = (one.made, one.version);
            if !known.contains_key(&key) {
                known.insert(key, self.register.newest(one.made, one.version).await?);
            }
            if let Some(Some(version)) = known.get(&key) {
                let notes = version.notes.as_ref().map(ToString::to_string);
                let new = NewFirmware { version: version.name.clone(), notes, size: version.size };
                offers.push(Offer { device: one.device, number: version.number, new });
            }
        }
        Ok(offers)
    }
}

impl Plugins {
    /// Looks for updates once a day, and when there is another device or another version.
    pub(crate) async fn keep_checking(&self) {
        sleep(FIRST).await;
        loop {
            if let Ok(software) = self.0.own.ask::<Vec<Software>>(&Ask::Software).await
                && self.0.makers.is_due(&software)
                && let Err(error) = self.look_for_updates(software, "The hub checks once a day").await
            {
                tracing::warn!(%error, "Couldn't check for updates of the devices");
                sleep(FIRST * 60).await;
            }
            sleep(NOTICES).await;
        }
    }

    /// Looks for updates for all devices now.
    pub async fn check_updates(&self) -> Result<()> {
        let software = self.0.own.ask(&Ask::Software).await?;
        self.look_for_updates(software, "Someone asked for it").await
    }

    async fn look_for_updates(&self, software: Vec<Software>, because: &str) -> Result<()> {
        let makers = &self.0.makers;
        let looked = makers.look(&software).await;
        let said = match &looked {
            Ok(_) => Entry::hub("firmware", "Checked for device updates"),
            Err(error) => Entry::hub("firmware", "Couldn't check for device updates").failed(error.to_string()),
        };
        let said = said.because(because).sent(REGISTER, "The model numbers and versions of your Matter devices");
        makers.journal.write(None, said.routine()).await;
        let found = Found { software, offers: looked?, checked: Timestamp::now() };
        *makers.found.lock() = Some(found);
        let Some(offer) = makers.known() else { return Ok(()) };
        self.0.own.ask::<Value>(&offer).await.map(drop)
    }

    /// Begins to update a device. How it goes on is in [`Plugins::inside`].
    pub async fn update_device(&self, id: Uuid) -> Result<()> {
        let device = self.own_device(id).await?;
        self.0.own.ask::<Value>(&Ask::Update { device }).await?;
        let plugins = self.clone();
        tokio::spawn(async move {
            if let Err(error) = plugins.bring(id, device).await {
                tracing::warn!(%error, "Couldn't get the update of a device");
                let stop = Ask::StopUpdate { device, problem: Some(error.to_string()) };
                let _ = plugins.0.own.ask::<Value>(&stop).await;
            }
        });
        Ok(())
    }

    /// Gets the newest software for a device, and hands it to the smart home.
    async fn bring(&self, id: Uuid, device: Uuid) -> Result<()> {
        let makers = &self.0.makers;
        let software: Vec<Software> = self.0.own.ask(&Ask::Software).await?;
        let own = software.into_iter().find(|one| one.device == device).ok_or(PluginsError::NotFound)?;
        let version = makers.register.newest(own.made, own.version).await?;
        let version = version.ok_or_else(|| PluginsError::Refused("There is no update for this device".into()))?;
        let bytes = makers.register.fetch(&version).await;
        let name = house::one(&self.0.home, id).await?.0.name;
        let entry = match &bytes {
            Ok(_) => Entry::hub("firmware:download", format!("Downloaded version {} for {name}", version.name)),
            Err(error) => {
                Entry::hub("firmware:download", format!("Couldn't download version {} for {name}", version.name))
                    .failed(error.to_string())
            }
        };
        let entry = entry.because("Someone asked for the update").sent(version.host(), "A request for the file");
        makers.journal.write(None, entry).await;
        let file = makers.folder.join(format!("{}.ota", Uuid::now_v7()));
        let written = tokio::fs::write(&file, bytes?).await;
        let installs = match written {
            Ok(()) => self.0.own.ask::<Value>(&Ask::Install { device, file: file.clone() }).await.map(drop),
            Err(error) => Err(PluginsError::Refused(format!("The update can't be saved: {error}"))),
        };
        let _ = tokio::fs::remove_file(&file).await;
        installs
    }

    pub async fn stop_update(&self, id: Uuid) -> Result<()> {
        let device = self.own_device(id).await?;
        self.0.own.ask::<Value>(&Ask::StopUpdate { device, problem: None }).await.map(drop)
    }
}
