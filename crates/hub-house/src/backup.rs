//! Reads a backup of Home Assistant.
//!
//! It is an archive of archives, one for each part of Home Assistant. Most of it is of no use here, so it is read once
//! from the beginning to the end without unpacking anything. It has passwords and keys in it, and none of them ends up
//! in an error.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};

use flate2::read::GzDecoder;
use hub_matter::{Keys, KeysError};
use hub_protocol::house::InBackup;
use serde_json::Value as Json;
use tar::Archive;
use tempfile::TempDir;
use zeroize::Zeroizing;

use crate::{Entity, foreign::Files};

/// Longer files have something else in them than what is needed here.
const LONGEST: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("The backup can't be read: {0}")]
    Io(#[from] io::Error),
    #[error("This isn't a backup of Home Assistant")]
    NotABackup,
    #[error(
        "The backup is encrypted. Download it from the backup page of Home Assistant, which removes the encryption"
    )]
    Encrypted,
    #[error(transparent)]
    Keys(#[from] KeysError),
}

/// What the hub takes over. All of it is optional, because not everybody uses all of Home Assistant.
#[derive(Default)]
pub struct Backup {
    /// Those of the Matter devices.
    pub keys: Option<Keys>,
    /// The dataset of the Thread network, with its keys.
    pub network: Option<Zeroizing<Vec<u8>>>,
    /// What people call their Matter devices, by the number of the device.
    pub names: BTreeMap<u64, String>,
    /// The values of the Matter devices, by the names under which they are in `recorded`.
    pub entities: Vec<Entity>,
    /// What it did besides that.
    files: Files,
    recorded: Option<TempDir>,
}

/// Where Home Assistant writes down what its devices say.
const RECORDED: &str = "home-assistant_v2.db";

impl Backup {
    /// What was recorded can be much, so it is unpacked in this folder for as long as this is there.
    pub fn open(file: impl AsRef<Path>, unpack: &Path) -> Result<Self, BackupError> {
        Self::read(BufReader::with_capacity(1024 * 1024, File::open(file)?), unpack)
    }

    pub fn read(from: impl Read, unpack: &Path) -> Result<Self, BackupError> {
        let mut backup = Self { recorded: Some(tempfile::tempdir_in(unpack)?), ..Self::default() };
        let mut is_backup = false;
        for entry in Archive::new(from).entries()? {
            let mut entry = entry?;
            let name = file_name(&entry);
            if name == "backup.json" {
                let about = json(&mut entry)?;
                if about["protected"] == Json::Bool(true) {
                    return Err(BackupError::Encrypted);
                }
                is_backup = true;
            } else if name.ends_with(".tar.gz") {
                backup.part(GzDecoder::new(entry))?;
            } else if name.ends_with(".tar") {
                backup.part(entry)?;
            }
        }
        if is_backup { Ok(backup) } else { Err(BackupError::NotABackup) }
    }

    /// The file with what was recorded, if there is one.
    pub fn recorded(&self) -> Option<PathBuf> {
        self.recorded.as_ref().map(|folder| folder.path().join(RECORDED)).filter(|file| file.exists())
    }

    /// What people see before they import it.
    pub fn found(&self) -> InBackup {
        InBackup {
            devices: self.names.values().filter(|_| self.keys.is_some()).cloned().collect(),
            has_network: self.network.is_some(),
            has_history: self.recorded().is_some() && !self.entities.is_empty(),
            automations: self.files.automations(),
            others: self.files.others(),
            problem: None,
        }
    }

    /// Reads one of the archives inside.
    fn part(&mut self, from: impl Read) -> Result<(), BackupError> {
        for entry in Archive::new(from).entries()? {
            let mut entry = entry?;
            let path = entry.path().ok().and_then(|path| Some(path.to_str()?.replace('\\', "/"))).unwrap_or_default();
            let text = || {
                let mut text = String::new();
                entry.by_ref().take(LONGEST).read_to_string(&mut text).ok().map(|_| text)
            };
            if self.files.take(&path, text) {
                continue;
            }
            match file_name(&entry).as_str() {
                "chip.json" => {
                    let mut text = Zeroizing::new(String::new());
                    entry.by_ref().take(LONGEST).read_to_string(&mut text)?;
                    self.keys = Some(Keys::from_home_assistant(&text)?);
                }
                "thread.datasets" => self.network = network(&json(&mut entry)?),
                "core.device_registry" => {
                    self.files.devices = json(&mut entry)?;
                    self.names = names(&self.files.devices);
                }
                "core.entity_registry" => {
                    self.files.entities = json(&mut entry)?;
                    self.entities = entities(&self.files.entities);
                }
                // What was written last is in a file of its own.
                name if name.strip_prefix(RECORDED).is_some_and(|rest| rest.is_empty() || rest == "-wal") => {
                    if let Some(folder) = &self.recorded {
                        io::copy(&mut entry, &mut File::create(folder.path().join(name))?)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn file_name(entry: &tar::Entry<'_, impl Read>) -> String {
    let path = entry.path().ok();
    path.and_then(|path| Some(path.file_name()?.to_str()?.to_owned())).unwrap_or_default()
}

fn json(from: &mut impl Read) -> Result<Json, BackupError> {
    serde_json::from_reader(BufReader::new(from.take(LONGEST))).map_err(|_| BackupError::NotABackup)
}

/// The Thread network that Home Assistant prefers. It knows others as well, such as that of a speaker.
fn network(file: &Json) -> Option<Zeroizing<Vec<u8>>> {
    let data = &file["data"];
    let datasets = data["datasets"].as_array()?;
    let preferred = datasets.iter().find(|one| !one["id"].is_null() && one["id"] == data["preferred_dataset"]);
    let hex = preferred.or(datasets.first())?["tlv"].as_str()?.as_bytes();
    let byte = |two: &[u8]| u8::from_str_radix(str::from_utf8(two).ok()?, 16).ok();
    hex.chunks(2).map(byte).collect::<Option<Vec<u8>>>().map(Zeroizing::new)
}

/// What people have called each Matter device, or else what its maker calls it.
fn names(file: &Json) -> BTreeMap<u64, String> {
    let named = |device: &Json| {
        let node = device["identifiers"].as_array()?.iter().find_map(|identifier| {
            let [domain, name] = identifier.as_array()?.as_slice() else { return None };
            // Such as `deviceid_<home>-<node>-MatterNodeDevice`. A bridge has more devices, which end differently.
            let name = name.as_str().filter(|_| domain == "matter")?.strip_prefix("deviceid_")?;
            let (_, rest) = name.split_once('-')?;
            u64::from_str_radix(rest.strip_suffix("-MatterNodeDevice")?, 16).ok()
        })?;
        let name = device["name_by_user"].as_str().or(device["name"].as_str())?;
        Some((node, name.to_owned()))
    };
    file["data"]["devices"].as_array().into_iter().flatten().filter_map(named).collect()
}

fn entities(file: &Json) -> Vec<Entity> {
    let entity = |one: &Json| {
        let is_matter = one["platform"] == "matter";
        is_matter.then(|| Entity::read(one["entity_id"].as_str()?, one["unique_id"].as_str()?)).flatten()
    };
    file["data"]["entities"].as_array().into_iter().flatten().filter_map(entity).collect()
}

#[cfg(test)]
mod tests {
    use flate2::{Compression, write::GzEncoder};
    use serde_json::json;
    use tar::{Builder, Header};

    use super::*;

    fn archive(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut builder = Builder::new(Vec::new());
        for (name, bytes) in files {
            let mut header = Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o600);
            builder.append_data(&mut header, name, bytes.as_slice()).unwrap();
        }
        builder.into_inner().unwrap()
    }

    fn packed(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        io::Write::write_all(&mut encoder, &archive(files)).unwrap();
        encoder.finish().unwrap()
    }

    fn backup(about: &Json, files: &[(&str, Vec<u8>)], unpack: &Path) -> Result<Backup, BackupError> {
        let files = [("./backup.json", about.to_string().into_bytes()), ("./homeassistant.tar.gz", packed(files))];
        Backup::read(archive(&files).as_slice(), unpack)
    }

    #[test]
    fn reads_the_network_and_the_names() {
        let datasets = json!({ "data": {
            "preferred_dataset": "b",
            "datasets": [{ "id": "a", "tlv": "0E01" }, { "id": "b", "tlv": "0e0800FF" }],
        }});
        let device = |node: &str, name: Json, by_user: Json| json!({ "identifiers": [["matter", "serial_1"], ["matter", node]], "name": name, "name_by_user": by_user });
        let devices = json!({ "data": { "devices": [
            device("deviceid_00000000000000AA-000000000000000F-MatterNodeDevice", json!("Plug"), json!("Heater")),
            device("deviceid_00000000000000AA-0000000000000010-MatterNodeDevice", json!("Lamp"), Json::Null),
            device("deviceid_00000000000000AA-0000000000000011-3", json!("Behind a bridge"), Json::Null),
            { "identifiers": [["hue", "deviceid_1-2-MatterNodeDevice"]], "name": "Not Matter", "name_by_user": null },
        ]}});
        let entities = json!({ "data": { "entities": [
            { "entity_id": "switch.heater", "platform": "matter", "unique_id": "AA-000000000000000F-MatterNodeDevice-1-Plug-6-0" },
            { "entity_id": "switch.other", "platform": "hue", "unique_id": "AA-000000000000000F-MatterNodeDevice-1-Plug-6-0" },
        ]}});
        let files = [
            ("data/.storage/core.entity_registry", entities.to_string().into_bytes()),
            ("data/.storage/thread.datasets", datasets.to_string().into_bytes()),
            ("data/.storage/core.device_registry", devices.to_string().into_bytes()),
            ("data/home-assistant_v2.db", vec![0; 100_000]),
            ("data/automations.yaml", b"- id: '1'\n  alias: Hall\n".to_vec()),
        ];
        let folder = tempfile::tempdir().unwrap();
        let read = backup(&json!({ "protected": false }), &files, folder.path()).unwrap();
        assert_eq!(read.network.as_deref(), Some(&vec![0x0E, 8, 0, 0xFF]));
        assert_eq!(read.names, BTreeMap::from([(15, "Heater".to_owned()), (16, "Lamp".to_owned())]));
        assert!(read.keys.is_none());
        assert_eq!(read.entities.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["switch.heater"]);
        assert_eq!(read.recorded().unwrap().metadata().unwrap().len(), 100_000);
        let found = read.found();
        assert!(found.devices.is_empty(), "nobody can talk to them without the keys");
        assert_eq!((found.has_network, found.has_history, &*found.automations[0].name), (true, true, "Hall"));
    }

    #[test]
    fn says_what_is_wrong() {
        let folder = tempfile::tempdir().unwrap();
        let encrypted = backup(&json!({ "protected": true }), &[], folder.path());
        assert!(matches!(encrypted, Err(BackupError::Encrypted)));
        let other = archive(&[("holiday.txt", b"Hello".to_vec())]);
        assert!(matches!(Backup::read(other.as_slice(), folder.path()), Err(BackupError::NotABackup)));
        assert!(Backup::read(&b"no archive"[..], folder.path()).is_err());
        let broken = backup(&json!({ "protected": false }), &[("data/chip.json", b"{}".to_vec())], folder.path());
        assert!(matches!(broken, Err(BackupError::Keys(KeysError::NotTheFile))));
    }
}
