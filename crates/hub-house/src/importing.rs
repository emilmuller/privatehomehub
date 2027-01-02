//! Moving a home from Home Assistant to here, with a backup of it. The keys of its networks take the place of the ones
//! that the smart home has made for itself, so it begins anew with them while it runs.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use hub_house_line::{Imported, OldDevice};
use hub_protocol::house::InBackup;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::{
    sync::{Notify, oneshot},
    task::spawn_blocking,
    time::sleep,
};

use crate::{Backup, SmartHome, SmartHomeError, home::refused, store::Moves};

/// What the old network still had to write down is written by then.
const SETTLED: Duration = Duration::from_millis(600);
const TAKEN: &str = "Your hub already has Matter devices of its own, so the devices in this backup can't be imported. Share \
                     each one with your hub instead: select “Share device” on its page in Home Assistant, and enter the \
                     code here under + > Add device.";
const NOTHING: &str = "There are no Matter devices in this backup";

/// A backup that somebody imports right now.
#[derive(Default)]
pub struct Import {
    next: Mutex<Option<(Backup, oneshot::Sender<Result<Imported, SmartHomeError>>)>>,
    begins: Notify,
}

impl SmartHome {
    async fn open_backup(&self, file: PathBuf) -> Result<Backup, SmartHomeError> {
        let unpack = self.0.folder.clone();
        let opened = spawn_blocking(move || Backup::open(file, &unpack)).await.map_err(std::io::Error::from)?;
        opened.or_else(|error| refused(error.to_string()))
    }

    /// What there is in a backup of Home Assistant.
    pub(crate) async fn look_into(&self, file: PathBuf) -> Result<InBackup, SmartHomeError> {
        let backup = self.open_backup(file).await?;
        let mut found = InBackup { problem: self.problem(&backup)?.map(str::to_owned), ..backup.found() };
        if found.problem.is_some() {
            // Nobody knows here which plug is which one there.
            found.appliances.clear();
        } else if self.is_from_here(&backup)? {
            let new = self.new_ones(&backup)?;
            found.here = backup.devices.keys().filter(|node| self.with_number(**node).is_some()).count();
            found.devices = new.values().map(|one| one.name.clone()).collect();
            found.rooms.retain(|name| new.values().any(|one| one.room.as_ref().is_some_and(|room| room.name == *name)));
            (found.has_network, found.has_history) = (false, found.has_history && !new.is_empty());
        }
        Ok(found)
    }

    /// What is in there to connect with a service.
    pub(crate) async fn saved_for(&self, file: PathBuf, service: &str) -> Result<Vec<Value>, SmartHomeError> {
        Ok(self.open_backup(file).await?.saved_for(service))
    }

    /// What people called the devices of a service in there.
    pub(crate) async fn called(&self, file: PathBuf, service: &str) -> Result<Vec<OldDevice>, SmartHomeError> {
        Ok(self.open_backup(file).await?.called(service))
    }

    /// Why its devices can't be taken over.
    fn problem(&self, backup: &Backup) -> Result<Option<&'static str>, SmartHomeError> {
        let broken = |error: anyhow::Error| SmartHomeError::Safe(error.to_string());
        let Some(theirs) = &backup.keys else { return Ok(Some(NOTHING)) };
        let Some(own) = self.secrets().matter().map_err(broken)? else { return Ok(None) };
        let home = |keys: &hub_matter::Keys| keys.home().map_err(|error| broken(error.into()));
        let is_free = self.0.devices.lock().is_empty() || home(&own)? == home(theirs)?;
        Ok((!is_free).then_some(TAKEN))
    }

    /// Whether its devices are in the network that this already has, because somebody has imported them before.
    fn is_from_here(&self, backup: &Backup) -> Result<bool, SmartHomeError> {
        let broken = |error: anyhow::Error| SmartHomeError::Safe(error.to_string());
        if backup.keys.is_none() || self.0.devices.lock().is_empty() {
            return Ok(false);
        }
        let has_network = backup.network.is_none() || self.secrets().thread().map_err(broken)?.is_some();
        Ok(has_network && self.problem(backup)?.is_none())
    }

    /// The devices in it that aren't here yet. Whoever has removed one here doesn't want it back.
    fn new_ones(&self, backup: &Backup) -> Result<BTreeMap<u64, Moves>, SmartHomeError> {
        let removed = self.removed()?;
        let is_new = |node: &u64| self.with_number(*node).is_none() && !removed.contains(node);
        let new = backup.devices.iter().filter(|(node, _)| is_new(node));
        Ok(new.map(|(node, moves)| (*node, moves.clone())).collect())
    }

    /// Takes over the devices and the network. The history follows. Returns what the hub has to go on with.
    pub(crate) async fn import(&self, file: PathBuf) -> Result<Imported, SmartHomeError> {
        self.hand_over(self.open_backup(file).await?).await
    }

    async fn hand_over(&self, backup: Backup) -> Result<Imported, SmartHomeError> {
        if let Some(problem) = self.problem(&backup)? {
            return refused(problem);
        }
        if self.is_from_here(&backup)? {
            // Nothing that works has to stop for it, and what somebody has changed here since then stays.
            let new = self.new_ones(&backup)?;
            if !new.is_empty() {
                self.take_over(&new)?;
                if let Some(matter) = &*self.0.matter.read() {
                    new.keys().for_each(|node| matter.devices.follow(*node));
                }
            }
            tracing::info!(devices = new.len(), "Imported what was missing from Home Assistant");
            return Ok(self.goes_on_with(backup));
        }
        let (done, is_done) = oneshot::channel();
        *self.0.import.next.lock() = Some((backup, done));
        self.0.import.begins.notify_one();
        is_done.await.unwrap_or_else(|_| refused("The import was interrupted. Try again."))
    }

    /// Returns when nobody may talk with the devices any more, because the keys change. After that comes
    /// [`change_keys`](Self::change_keys).
    pub async fn begins_anew(&self) {
        self.0.import.begins.notified().await;
    }

    /// Does what waits, now that nobody talks with the devices.
    pub async fn change_keys(&self) {
        let Some((backup, done)) = self.0.import.next.lock().take() else { return };
        sleep(SETTLED).await;
        let _ = done.send(self.take_backup(&backup).map(|()| self.goes_on_with(backup)));
    }

    /// What the hub has to go on with, now that the devices are here. Their history follows.
    fn goes_on_with(&self, backup: Backup) -> Imported {
        let part = |node, endpoint| Some(format!("{}/{endpoint}", self.with_number(node)?));
        let all = Imported::All { automations: backup.automations(&part), appliances: backup.appliances(&part) };
        let home = self.clone();
        drop(spawn_blocking(move || home.take_history(&backup)));
        all
    }

    /// Everything but the history.
    pub fn take_backup(&self, backup: &Backup) -> Result<(), SmartHomeError> {
        if let Some(problem) = self.problem(backup)? {
            return refused(problem);
        }
        let Some(keys) = &backup.keys else { return refused(NOTHING) };
        let broken = |error: anyhow::Error| SmartHomeError::Safe(error.to_string());
        if let Some(network) = &backup.network {
            self.secrets().keep_thread(network).map_err(broken)?;
        }
        self.secrets().keep_matter(keys).map_err(broken)?;
        let count = self.take_over(&backup.devices)?;
        tracing::info!(devices = count, "Imported from Home Assistant");
        Ok(())
    }

    /// Can take minutes.
    pub fn take_history(&self, backup: &Backup) -> usize {
        let Some(recorded) = backup.recorded() else { return 0 };
        match self.take_over_recorded(&recorded, &backup.entities) {
            Ok(count) => {
                tracing::info!(values = count, "Imported the history of Home Assistant");
                count
            }
            Err(error) => {
                tracing::warn!("The history of Home Assistant can't be imported: {error}");
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use hub_history::{Kind, Reading, Series};
    use hub_house_line::News;
    use hub_matter::Keys;
    use jiff::Timestamp;
    use zeroize::Zeroizing;

    use super::*;
    use crate::{
        program::keep_in_touch,
        store::{Moves, Room},
    };

    fn backup(lamp: &str) -> Backup {
        let mut backup = Backup::default();
        backup.keys = Some(Keys::new().unwrap());
        backup.network = Some(Zeroizing::new(vec![0x0E, 8, 0, 0xFF]));
        let room = Some(Room { name: "Hall".into(), floor: None });
        backup.devices = BTreeMap::from([(15, Moves { name: lamp.to_owned(), room })]);
        backup
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_home_moves_in_while_the_smart_home_runs() {
        let folder = tempfile::tempdir().unwrap();
        let home = SmartHome::open(folder.path()).unwrap();
        let (end, ended) = oneshot::channel::<()>();
        let running = {
            let home = home.clone();
            tokio::spawn(async move { keep_in_touch(&home, None, async { drop(ended.await) }).await })
        };
        while home.secrets().matter().unwrap().is_none() {
            sleep(Duration::from_millis(20)).await;
        }
        let (rows, mut news) = home.follow();
        assert!(rows.is_empty());

        let backup = backup("Lamp");
        let keys = backup.keys.clone().unwrap();
        let theirs = keys.home().unwrap();
        home.hand_over(backup).await.unwrap();
        assert_eq!(home.secrets().matter().unwrap().unwrap().home().unwrap(), theirs);
        assert_eq!(home.secrets().thread().unwrap().unwrap().as_slice(), [0x0E, 8, 0, 0xFF]);
        let said = news.recv().await.unwrap();
        let News::Changed { rows } = said else { panic!("the hub hears of the devices at once: {said:?}") };
        assert_eq!((rows[0].name.as_str(), rows[0].room.as_deref()), ("Lamp", Some("Hall")));

        // It talks with them now.
        while home.0.matter.read().is_none() {
            sleep(Duration::from_millis(20)).await;
        }
        // The same backup once more only brings what is missing, and leaves alone what somebody has changed since then.
        let mut again = self::backup("Lamp");
        again.keys = Some(keys);
        let lamp = home.with_number(15).unwrap();
        home.rename(&format!("{lamp}/1"), "Reading lamp").unwrap();
        again.devices.insert(16, Moves { name: "Plug".into(), room: None });
        home.hand_over(again).await.unwrap();
        assert!(home.0.matter.read().is_some(), "nothing stops for it");
        assert_eq!(home.with_number(15), Some(lamp));
        let names: BTreeSet<_> = home.follow().0.into_iter().map(|row| row.name).collect();
        assert_eq!(names, ["Plug", "Reading lamp"].map(str::to_owned).into());

        // What the history knows about the battery of one that doesn't answer is often why.
        let series = Series {
            device: lamp.to_string(),
            name: "0/47/12".into(),
            unit: Some("percent".into()),
            kind: Kind::Holds,
        };
        home.0.history.record(&series, Timestamp::UNIX_EPOCH, Reading::Number(10.));
        home.0.history.silent(&lamp.to_string(), Timestamp::now());
        home.remember_batteries();
        let row = home.follow().0.into_iter().find(|row| row.name == "Reading lamp").unwrap();
        assert_eq!(row.details.battery, Some(10.));

        // Nobody else can take the place of these.
        let other = home.hand_over(self::backup("Other")).await.unwrap_err();
        assert!(other.to_string().contains("Share"), "{other}");
        let nothing = home.hand_over(Backup::default()).await.unwrap_err();
        assert_eq!(nothing.to_string(), NOTHING);
        drop(end);
        running.await.unwrap().unwrap();
    }
}
