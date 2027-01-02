//! What the smart home remembers of its devices when it is off: their names, how to reach them, and what they last said.
//!
//! The history is somewhere else (`hub-history`). This is only the last of everything, so that a device that is gone can
//! still be looked at.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use hub_house_line::{Floor, RuleLine};
use hub_matter::{Attribute, Place, Value, Versions};
use hub_protocol::house::Happened;
use jiff::Timestamp;
use redb::{
    Database, Key, ReadTransaction, ReadableDatabase, ReadableTable, TableDefinition, Value as Kept, WriteTransaction,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value as Json};
use uuid::Uuid;

use crate::guests::Known as Guest;

/// As JSON, because it gets new fields over the years.
const DEVICES: TableDefinition<'_, u128, &[u8]> = TableDefinition::new("devices");
const VALUES: TableDefinition<'_, u128, &[u8]> = TableDefinition::new("values");
/// The numbers of devices that somebody has removed. One that was offline then may come back, and doesn't know it.
const REMOVED: TableDefinition<'_, u64, ()> = TableDefinition::new("removed");
/// Those that the hub reaches in another way, as JSON.
const GUESTS: TableDefinition<'_, u128, &[u8]> = TableDefinition::new("guests");
/// TVs and speakers that the smart home talks with itself, which are the same otherwise. A version before 0.5 knows nothing
/// of them, and would take them for guests that the hub has forgotten.
const PLAYERS: TableDefinition<'_, u128, &[u8]> = TableDefinition::new("players");
/// What the rules need when the hub is gone, as JSON: `files`, and `place`.
const RULES: TableDefinition<'_, &str, &[u8]> = TableDefinition::new("rules");
/// What a rule has kept, by its file and the name of it.
const SAVED: TableDefinition<'_, (&str, &str), &[u8]> = TableDefinition::new("saved");
/// The last things that the rules of a file did, by a number that goes up.
const LINES: TableDefinition<'_, (&str, u64), &[u8]> = TableDefinition::new("lines");
/// redb takes a gigabyte if nobody says anything.
const CACHE: usize = 4 << 20;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("The list of devices can't be read or written: {0}")]
    File(#[from] redb::Error),
    #[error("The list of devices has something in it that can't be read: {0}")]
    Strange(#[from] serde_json::Error),
}

macro_rules! from {
    ($($error:ty),*) => {
        $(impl From<$error> for StoreError {
            fn from(error: $error) -> Self {
                Self::File(error.into())
            }
        })*
    };
}

from!(redb::DatabaseError, redb::TransactionError, redb::TableError, redb::StorageError, redb::CommitError);

fn copy_table<K: Key + 'static, V: Kept + 'static>(
    read: &ReadTransaction,
    write: &WriteTransaction,
    table: TableDefinition<'_, K, V>,
) -> Result<(), StoreError> {
    let mut to = write.open_table(table)?;
    for entry in read.open_table(table)?.iter()? {
        let (key, value) = entry?;
        to.insert(key.value(), value.value())?;
    }
    Ok(())
}

/// A device of the smart home. Its id belongs to it and not to its connection, so one that is replaced by a new one can
/// keep its name, its rules and its history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub id: Uuid,
    pub name: String,
    /// Somebody has chosen the name. If not, it's what the device calls itself.
    #[serde(default)]
    pub is_named: bool,
    /// Names that somebody has chosen for its parts, if it has several, such as two sockets.
    #[serde(default)]
    pub parts: BTreeMap<String, String>,
    /// Its number in the Matter network of this home.
    pub node: u64,
    pub added_at: Timestamp,
    /// The number of the last thing that happened at it. What comes before is known already.
    #[serde(default)]
    pub last_event: Option<u64>,
    /// Where it was when it was last connected. After a restart, this saves the wait until it registers again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// What it is called in code. It changes with the name for as long as no rule uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_code: Option<String>,
    /// Where it was in Home Assistant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<Room>,
}

/// Where a device was in the home that it comes from. The hub knows where it is now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<Floor>,
}

/// A device that comes from Home Assistant.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Moves {
    pub name: String,
    pub room: Option<Room>,
}

/// What a device last said.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Last {
    pub heard: Option<Timestamp>,
    pub values: Vec<(Attribute, Value, Timestamp)>,
    /// Which of the values the device doesn't have to say again if they are still the same.
    #[serde(default)]
    pub versions: Versions,
    /// The newest last.
    pub happened: Vec<Happened>,
    /// When the hub has lost it.
    #[serde(default)]
    pub lost: Vec<Timestamp>,
    /// The address of its radio, if it uses Thread.
    #[serde(default)]
    pub radio: Option<u64>,
}

pub struct Store(Database);

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::begin(Database::builder().set_cache_size(CACHE).create(path)?)
    }

    fn begin(database: Database) -> Result<Self, StoreError> {
        let write = database.begin_write()?;
        // Opening a table makes it, so that all of them are there for whoever reads later.
        write.open_table(DEVICES)?;
        write.open_table(VALUES)?;
        write.open_table(REMOVED)?;
        write.open_table(GUESTS)?;
        write.open_table(PLAYERS)?;
        write.open_table(RULES)?;
        write.open_table(SAVED)?;
        write.open_table(LINES)?;
        write.commit()?;
        Ok(Self(database))
    }

    /// Writes all of it into a new file.
    pub fn copy_to(&self, path: &Path) -> Result<(), StoreError> {
        let (read, copy) = (self.0.begin_read()?, Self::open(path)?);
        let write = copy.0.begin_write()?;
        copy_table(&read, &write, DEVICES)?;
        copy_table(&read, &write, VALUES)?;
        copy_table(&read, &write, REMOVED)?;
        copy_table(&read, &write, GUESTS)?;
        copy_table(&read, &write, PLAYERS)?;
        copy_table(&read, &write, RULES)?;
        copy_table(&read, &write, SAVED)?;
        copy_table(&read, &write, LINES)?;
        write.commit()?;
        Ok(())
    }

    /// All devices, with what they last said. That can be made anew, so a device whose values can't be read is there all
    /// the same.
    pub fn all(&self) -> Result<Vec<(Known, Last)>, StoreError> {
        let read = self.0.begin_read()?;
        let (devices, values) = (read.open_table(DEVICES)?, read.open_table(VALUES)?);
        let mut all = Vec::new();
        for entry in devices.iter()? {
            let (id, known) = entry?;
            let last = values.get(id.value())?.map(|last| serde_json::from_slice(last.value()));
            let last = last.transpose().unwrap_or_else(|error| {
                tracing::warn!(%error, "What a device last said can't be read");
                None
            });
            all.push((serde_json::from_slice(known.value())?, last.unwrap_or_default()));
        }
        Ok(all)
    }

    pub fn keep(&self, known: &[&Known]) -> Result<(), StoreError> {
        let write = self.0.begin_write()?;
        for known in known {
            let text = serde_json::to_vec(known)?;
            write.open_table(DEVICES)?.insert(known.id.as_u128(), text.as_slice())?;
        }
        write.commit()?;
        Ok(())
    }

    pub fn keep_last(&self, all: &[(&Known, Last)]) -> Result<(), StoreError> {
        let write = self.0.begin_write()?;
        for (known, last) in all {
            let (known_text, last) = (serde_json::to_vec(known)?, serde_json::to_vec(last)?);
            write.open_table(DEVICES)?.insert(known.id.as_u128(), known_text.as_slice())?;
            write.open_table(VALUES)?.insert(known.id.as_u128(), last.as_slice())?;
        }
        write.commit()?;
        Ok(())
    }

    /// One that can't be read is left out. The hub says again how it is.
    pub fn guests(&self) -> Result<Vec<Guest>, StoreError> {
        let read = self.0.begin_read()?;
        let mut all = Vec::new();
        for table in [GUESTS, PLAYERS] {
            for entry in read.open_table(table)?.iter()? {
                all.extend(serde_json::from_slice(entry?.1.value()).ok());
            }
        }
        Ok(all)
    }

    pub fn keep_guests(&self, guests: &[&Guest]) -> Result<(), StoreError> {
        let write = self.0.begin_write()?;
        for one in guests {
            let text = serde_json::to_vec(one)?;
            let table = if one.player.is_some() { PLAYERS } else { GUESTS };
            write.open_table(table)?.insert(one.guest.id.as_u128(), text.as_slice())?;
        }
        write.commit()?;
        Ok(())
    }

    pub fn forget_guests(&self, ids: &[Uuid]) -> Result<(), StoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        let write = self.0.begin_write()?;
        for id in ids {
            write.open_table(GUESTS)?.remove(id.as_u128())?;
            write.open_table(PLAYERS)?.remove(id.as_u128())?;
        }
        write.commit()?;
        Ok(())
    }

    /// Forgets a device, and remembers that it is gone.
    pub fn remove(&self, id: Uuid, node: u64) -> Result<(), StoreError> {
        let write = self.0.begin_write()?;
        write.open_table(DEVICES)?.remove(id.as_u128())?;
        write.open_table(VALUES)?.remove(id.as_u128())?;
        write.open_table(REMOVED)?.insert(node, ())?;
        write.commit()?;
        Ok(())
    }

    /// A device has turned out to be one that was here before, which `known` is now. Forgets the new one with this id, and
    /// that the other had this number.
    pub fn merge(&self, known: &Known, new: Uuid, node: u64) -> Result<(), StoreError> {
        let text = serde_json::to_vec(known)?;
        let write = self.0.begin_write()?;
        write.open_table(DEVICES)?.remove(new.as_u128())?;
        write.open_table(DEVICES)?.insert(known.id.as_u128(), text.as_slice())?;
        write.open_table(VALUES)?.remove(new.as_u128())?;
        write.open_table(REMOVED)?.insert(node, ())?;
        write.commit()?;
        Ok(())
    }

    pub fn removed(&self) -> Result<BTreeSet<u64>, StoreError> {
        let removed = self.0.begin_read()?.open_table(REMOVED)?;
        let mut all = BTreeSet::new();
        for entry in removed.iter()? {
            all.insert(entry?.0.value());
        }
        Ok(all)
    }

    /// Something that the rules need, by its name.
    pub fn rules<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, StoreError> {
        let table = self.0.begin_read()?.open_table(RULES)?;
        Ok(table.get(name)?.map(|text| serde_json::from_slice(text.value())).transpose()?)
    }

    pub fn keep_rules(&self, name: &str, value: &impl Serialize) -> Result<(), StoreError> {
        let text = serde_json::to_vec(value)?;
        let write = self.0.begin_write()?;
        write.open_table(RULES)?.insert(name, text.as_slice())?;
        write.commit()?;
        Ok(())
    }

    /// What all rules have kept, by file.
    pub fn saved(&self) -> Result<BTreeMap<String, Map<String, Json>>, StoreError> {
        let table = self.0.begin_read()?.open_table(SAVED)?;
        let mut all: BTreeMap<String, Map<String, Json>> = BTreeMap::new();
        for entry in table.iter()? {
            let (key, value) = entry?;
            let (file, name) = key.value();
            all.entry(file.into()).or_default().insert(name.into(), serde_json::from_slice(value.value())?);
        }
        Ok(all)
    }

    /// What the rules did last, by file, the newest last. One that can't be read is left out.
    pub fn lines(&self) -> Result<Vec<(String, u64, RuleLine)>, StoreError> {
        let table = self.0.begin_read()?.open_table(LINES)?;
        let mut all = Vec::new();
        for entry in table.iter()? {
            let (key, line) = entry?;
            let (file, number) = key.value();
            all.extend(serde_json::from_slice(line.value()).ok().map(|line| (file.to_owned(), number, line)));
        }
        Ok(all)
    }

    /// Adds what the rules did, by file and number, and forgets what is none.
    pub fn keep_lines(&self, new: &BTreeMap<(String, u64), Option<RuleLine>>) -> Result<(), StoreError> {
        let write = self.0.begin_write()?;
        {
            let mut table = write.open_table(LINES)?;
            for ((file, number), line) in new {
                match line {
                    Some(line) => drop(table.insert((&**file, *number), serde_json::to_vec(line)?.as_slice())?),
                    None => drop(table.remove((&**file, *number))?),
                }
            }
        }
        write.commit()?;
        Ok(())
    }

    /// Keeps values of rules, by file and name, and forgets those that are none.
    pub fn save(&self, new: &BTreeMap<(String, String), Option<Json>>) -> Result<(), StoreError> {
        let write = self.0.begin_write()?;
        for ((file, name), value) in new {
            let (mut table, key) = (write.open_table(SAVED)?, (file.as_str(), name.as_str()));
            match value {
                Some(value) => drop(table.insert(key, serde_json::to_vec(value)?.as_slice())?),
                None => drop(table.remove(key)?),
            }
        }
        write.commit()?;
        Ok(())
    }
}
