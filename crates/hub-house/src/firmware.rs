//! New software for the devices.
//!
//! The hub looks for it and brings the file, because the smart home has nothing to do with the internet. From then on it's
//! the smart home that gives it to the device, also when the hub is gone. One device gets it at a time: a radio network is
//! slow, and the others still have to be reached in it.

use std::{collections::BTreeMap, path::Path};

use hub_house_line::{Offer, Software};
use hub_matter::{Firmware as File, UpdateStep, Value};
use hub_protocol::house::{Firmware, UpdateStage, Updating};
use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::{sync::mpsc, task::AbortHandle};
use uuid::Uuid;

use crate::{
    SmartHome, SmartHomeError,
    home::{Device, NO_LONGER, refused},
    matter::cluster::INFORMATION,
};

/// The cluster of a device that takes new software from its controller.
const TAKES_UPDATES: u32 = 0x2A;
const VERSION: u32 = 9;
const VERSION_NAME: u32 = 10;

/// What there is for one device.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ForOne {
    /// The newer version.
    pub version: Option<String>,
    pub is_going: bool,
    /// Why it didn't work the last time.
    pub problem: Option<String>,
}

/// The new software that there is, and who gets it right now.
#[derive(Default)]
pub(crate) struct Shelf {
    inner: Mutex<Inner>,
    /// Held by whoever gives software to a device.
    turn: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Inner {
    offers: BTreeMap<Uuid, Offer>,
    checked: Option<Timestamp>,
    going: BTreeMap<Uuid, (Updating, Option<AbortHandle>)>,
}

fn updating(stage: UpdateStage) -> Updating {
    Updating { stage, since: Timestamp::now(), ..Updating::default() }
}

/// The number of the version that a device has.
fn version(device: &Device) -> Option<u32> {
    let version = device.values.get(0, INFORMATION, VERSION).and_then(Value::as_int);
    version.and_then(|version| u32::try_from(version).ok())
}

impl Shelf {
    pub fn there_is(&self, device: &Device) -> ForOne {
        let inner = self.inner.lock();
        let going = inner.going_for(device);
        ForOne {
            version: inner.new_for(device).map(|offer| offer.new.version.clone()),
            is_going: going.is_some_and(|going| !going.stage.is_over()),
            problem: going.and_then(|going| going.problem.clone()),
        }
    }

    pub fn about(&self, device: &Device) -> Option<Firmware> {
        let number = version(device)?;
        let name = device.values.text(0, INFORMATION, VERSION_NAME).map_or_else(|| number.to_string(), str::to_owned);
        let inner = self.inner.lock();
        Some(Firmware {
            version: name,
            new: inner.new_for(device).map(|offer| offer.new.clone()),
            checked: inner.checked,
            updating: inner.going_for(device).cloned(),
        })
    }

    fn change(&self, id: Uuid, change: impl FnOnce(&mut Updating)) {
        if let Some((going, _)) = self.inner.lock().going.get_mut(&id) {
            change(going);
        }
    }
}

impl Inner {
    /// What was newer when the hub looked can be old by now.
    fn new_for(&self, device: &Device) -> Option<&Offer> {
        let offer = self.offers.get(&device.known.id)?;
        version(device).is_some_and(|version| version < offer.number).then_some(offer)
    }

    /// That it didn't work once doesn't matter after the device has got the software in another way.
    fn going_for(&self, device: &Device) -> Option<&Updating> {
        let (going, _) = self.going.get(&device.known.id)?;
        (!going.stage.is_over() || self.new_for(device).is_some()).then_some(going)
    }
}

impl SmartHome {
    /// Which software the devices have, as far as they can get newer software in this way. Some only get it from the app
    /// of their maker.
    pub fn software(&self) -> Vec<Software> {
        let devices = self.0.devices.lock();
        let takes = |device: &&Device| device.values.clusters(0).contains(&TAKES_UPDATES);
        let known = devices.values().filter(takes).filter_map(|device| {
            Some(Software { device: device.known.id, made: device.made(), version: version(device)? })
        });
        known.collect()
    }

    /// Takes in which newer software there is.
    pub fn offer(&self, offers: Vec<Offer>, checked: Timestamp) {
        {
            let mut inner = self.0.shelf.inner.lock();
            inner.offers = offers.into_iter().map(|offer| (offer.device, offer)).collect();
            inner.checked = Some(checked);
        }
        let all: Vec<Uuid> = self.0.devices.lock().keys().copied().collect();
        all.into_iter().for_each(|id| self.look_again(id));
    }

    /// Somebody wants the newer software for a device. The hub gets it in the meantime.
    pub fn update(&self, id: Uuid) -> Result<(), SmartHomeError> {
        {
            let devices = self.0.devices.lock();
            let Some(device) = devices.get(&id) else { return refused(NO_LONGER) };
            let mut inner = self.0.shelf.inner.lock();
            if inner.new_for(device).is_none() {
                return refused("There is no update for this device");
            }
            if inner.going.get(&id).is_some_and(|(going, _)| !going.stage.is_over()) {
                return refused("This device is being updated already");
            }
            inner.going.insert(id, (updating(UpdateStage::Downloads), None));
        }
        self.look_again(id);
        Ok(())
    }

    /// Gives a device the software from a file, when no other one is getting any.
    pub fn install(&self, id: Uuid, file: &Path) -> Result<(), SmartHomeError> {
        let file = File::read(std::fs::read(file)?).or_else(|error| refused(error.to_string()))?;
        let Some(matter) = self.0.matter.read().clone() else { return refused("The smart home is still starting") };
        let node = self.0.devices.lock().get(&id).map(|device| device.known.node);
        let Some(node) = node else { return refused(NO_LONGER) };
        // Before the work begins, so that nobody can stop it without that being noticed.
        let mut inner = self.0.shelf.inner.lock();
        let is_wanted = |going: &(Updating, _)| going.0.stage == UpdateStage::Downloads;
        let Some((going, work)) = inner.going.get_mut(&id).filter(|going| is_wanted(going)) else {
            return refused("The update was stopped");
        };
        let home = self.clone();
        let task = tokio::spawn(async move {
            let _turn = home.0.shelf.turn.lock().await;
            let version = file.name.clone();
            let (says, mut said) = mpsc::unbounded_channel();
            let mut update = std::pin::pin!(matter.devices.update(node, file, says));
            let updated = loop {
                tokio::select! {
                    biased;
                    Some(step) = said.recv() => {
                        home.0.shelf.change(id, |going| *going = after(step, going));
                        home.look_again(id);
                    }
                    updated = &mut update => break updated,
                }
            };
            match updated {
                Ok(()) => {
                    tracing::info!(version, "Updated a device");
                    home.0.shelf.inner.lock().going.remove(&id);
                }
                Err(error) => {
                    tracing::warn!(%error, version, "A device couldn't be updated");
                    home.fail(id, error.to_string());
                }
            }
            home.look_again(id);
        });
        *going = updating(UpdateStage::Waits);
        *work = Some(task.abort_handle());
        drop(inner);
        self.look_again(id);
        Ok(())
    }

    fn fail(&self, id: Uuid, problem: String) {
        let failed = Updating { problem: Some(problem), ..updating(UpdateStage::Failed) };
        self.0.shelf.change(id, |going| *going = failed);
    }

    /// Nobody wants an update any more, or there is a problem with getting it.
    pub fn stop_update(&self, id: Uuid, problem: Option<String>) -> Result<(), SmartHomeError> {
        {
            let mut inner = self.0.shelf.inner.lock();
            let Some((going, work)) = inner.going.get(&id) else { return Ok(()) };
            if !going.stage.is_over() && !going.stage.can_stop() {
                return refused("The device is installing the update already");
            }
            if let Some(work) = work {
                work.abort();
            }
            if problem.is_none() {
                inner.going.remove(&id);
            }
        }
        if let Some(problem) = problem {
            self.fail(id, problem);
        }
        self.look_again(id);
        Ok(())
    }
}

/// How far it is after a step.
fn after(step: UpdateStep, before: &Updating) -> Updating {
    let (stage, done) = match step {
        UpdateStep::Asks => (UpdateStage::Asks, None),
        UpdateStep::Fetches { done, of } => (UpdateStage::Fetches, Some(done as f64 / of.max(1) as f64)),
        UpdateStep::Installs => (UpdateStage::Installs, None),
    };
    let since = if stage == before.stage { before.since } else { Timestamp::now() };
    Updating { stage, done, problem: None, since }
}
