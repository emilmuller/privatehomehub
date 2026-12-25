//! What a device remembers, in one file. Everything in it is sealed with a key from the account key, so a copy of the
//! file is worthless on its own.
//!
//! All changes that belong together are written together. That matters most for the keys of a chat: they move on with
//! every letter, so a letter and the keys that opened it must be saved in the same moment, or not at all.

use std::{
    collections::HashMap,
    path::Path,
    sync::{PoisonError, RwLock},
};

use hub_crypto::locker::Locker;
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{Error, content::Item};

/// What there is only one of.
const SINGLE: TableDefinition<&str, &[u8]> = TableDefinition::new("single");
/// The keys and groups, as the encryption library names them.
const KEYS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("keys");
const CHATS: TableDefinition<u128, &[u8]> = TableDefinition::new("chats");
/// By chat, number and letter.
const ITEMS: TableDefinition<(u128, i64, u128), &[u8]> = TableDefinition::new("items");
/// By the order in which they were made.
const JOBS: TableDefinition<u64, &[u8]> = TableDefinition::new("jobs");
/// Items the archive on the hub does not have yet.
const NOT_ARCHIVED: TableDefinition<(u128, i64, u128), ()> = TableDefinition::new("not_archived");

type Keys = RwLock<HashMap<Vec<u8>, Vec<u8>>>;

pub struct Store {
    database: Database,
    locker: Locker,
    /// Keys as they are in the file.
    saved: HashMap<Vec<u8>, Vec<u8>>,
}

fn failed(error: impl std::fmt::Display) -> Error {
    Error::Store(error.to_string())
}

fn key(item: &Item) -> (u128, i64, u128) {
    (item.chat.as_u128(), item.number, item.letter.as_u128())
}

/// Several changes that are written at once.
pub struct Changes<'a> {
    write: WriteTransaction,
    locker: &'a Locker,
}

impl Store {
    pub fn open(file: &Path, key: &[u8; 32]) -> Result<Self, Error> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        let database = Database::create(file).map_err(failed)?;
        let write = database.begin_write().map_err(failed)?;
        // Reading a table that was never written is an error, so all of them exist from the start.
        write.open_table(SINGLE).map_err(failed)?;
        write.open_table(KEYS).map_err(failed)?;
        write.open_table(CHATS).map_err(failed)?;
        write.open_table(ITEMS).map_err(failed)?;
        write.open_table(JOBS).map_err(failed)?;
        write.open_table(NOT_ARCHIVED).map_err(failed)?;
        write.commit().map_err(failed)?;
        Ok(Self { database, locker: Locker::new(key), saved: HashMap::new() })
    }

    fn read<T: DeserializeOwned>(&self, place: &[u8], sealed: &[u8]) -> Result<T, Error> {
        let data = self.locker.open(place, sealed).map_err(failed)?;
        serde_json::from_slice(&data).map_err(failed)
    }

    pub fn single<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Error> {
        let read = self.database.begin_read().map_err(failed)?;
        let table = read.open_table(SINGLE).map_err(failed)?;
        let sealed = table.get(name).map_err(failed)?;
        sealed.map(|sealed| self.read(name.as_bytes(), sealed.value())).transpose()
    }

    /// Puts the saved keys where the encryption library looks for them.
    pub fn load_keys(&mut self, keys: &Keys) -> Result<(), Error> {
        let read = self.database.begin_read().map_err(failed)?;
        for entry in read.open_table(KEYS).map_err(failed)?.iter().map_err(failed)? {
            let (name, sealed) = entry.map_err(failed)?;
            let value = self.locker.open(name.value(), sealed.value()).map_err(failed)?;
            self.saved.insert(name.value().to_vec(), value);
        }
        *keys.write().unwrap_or_else(PoisonError::into_inner) = self.saved.clone();
        Ok(())
    }

    pub fn chats<T: DeserializeOwned>(&self) -> Result<Vec<T>, Error> {
        let read = self.database.begin_read().map_err(failed)?;
        let table = read.open_table(CHATS).map_err(failed)?;
        let chats = table.iter().map_err(failed)?.map(|entry| {
            let (id, sealed) = entry.map_err(failed)?;
            self.read(&id.value().to_be_bytes(), sealed.value())
        });
        chats.collect()
    }

    pub fn jobs<T: DeserializeOwned>(&self) -> Result<Vec<(u64, T)>, Error> {
        let read = self.database.begin_read().map_err(failed)?;
        let table = read.open_table(JOBS).map_err(failed)?;
        let jobs = table.iter().map_err(failed)?.map(|entry| {
            let (id, sealed) = entry.map_err(failed)?;
            Ok((id.value(), self.read(&id.value().to_be_bytes(), sealed.value())?))
        });
        jobs.collect()
    }

    /// Everything that was said, in order.
    pub fn items(&self) -> Result<Vec<Item>, Error> {
        let read = self.database.begin_read().map_err(failed)?;
        let table = read.open_table(ITEMS).map_err(failed)?;
        let items = table.iter().map_err(failed)?.map(|entry| {
            let (id, sealed) = entry.map_err(failed)?;
            self.read(&id.value().2.to_be_bytes(), sealed.value())
        });
        items.collect()
    }

    /// Up to `most` items the archive does not have yet.
    pub fn not_archived(&self, most: usize) -> Result<Vec<Item>, Error> {
        let read = self.database.begin_read().map_err(failed)?;
        let waiting = read.open_table(NOT_ARCHIVED).map_err(failed)?;
        let items = read.open_table(ITEMS).map_err(failed)?;
        let mut found = Vec::new();
        for entry in waiting.iter().map_err(failed)?.take(most) {
            let id = entry.map_err(failed)?.0.value();
            if let Some(sealed) = items.get(id).map_err(failed)? {
                found.push(self.read(&id.2.to_be_bytes(), sealed.value())?);
            }
        }
        Ok(found)
    }

    /// Writes changes, and with them whatever became of the keys in the meantime.
    pub fn save(
        &mut self,
        keys: &Keys,
        change: impl FnOnce(&mut Changes<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let write = self.database.begin_write().map_err(failed)?;
        let mut changes = Changes { write, locker: &self.locker };
        change(&mut changes)?;
        let now = keys.read().unwrap_or_else(PoisonError::into_inner);
        let different: Vec<_> = now.iter().filter(|(name, value)| self.saved.get(*name) != Some(*value)).collect();
        let gone: Vec<_> = self.saved.keys().filter(|name| !now.contains_key(*name)).cloned().collect();
        {
            let mut table = changes.write.open_table(KEYS).map_err(failed)?;
            for (name, value) in &different {
                table.insert(name.as_slice(), self.locker.seal(name, value).as_slice()).map_err(failed)?;
            }
            for name in &gone {
                table.remove(name.as_slice()).map_err(failed)?;
            }
        }
        changes.write.commit().map_err(failed)?;
        for (name, value) in different {
            self.saved.insert(name.clone(), value.clone());
        }
        for name in gone {
            self.saved.remove(&name);
        }
        Ok(())
    }
}

impl Changes<'_> {
    fn seal(&self, place: &[u8], value: &impl Serialize) -> Vec<u8> {
        self.locker.seal(place, &serde_json::to_vec(value).expect("plain data"))
    }

    pub fn set_single(&mut self, name: &str, value: &impl Serialize) -> Result<(), Error> {
        let sealed = self.seal(name.as_bytes(), value);
        self.write.open_table(SINGLE).map_err(failed)?.insert(name, sealed.as_slice()).map_err(failed)?;
        Ok(())
    }

    pub fn set_chat(&mut self, id: Uuid, chat: &impl Serialize) -> Result<(), Error> {
        let id = id.as_u128();
        let sealed = self.seal(&id.to_be_bytes(), chat);
        self.write.open_table(CHATS).map_err(failed)?.insert(id, sealed.as_slice()).map_err(failed)?;
        Ok(())
    }

    pub fn set_job(&mut self, id: u64, job: &impl Serialize) -> Result<(), Error> {
        let sealed = self.seal(&id.to_be_bytes(), job);
        self.write.open_table(JOBS).map_err(failed)?.insert(id, sealed.as_slice()).map_err(failed)?;
        Ok(())
    }

    pub fn remove_job(&mut self, id: u64) -> Result<(), Error> {
        self.write.open_table(JOBS).map_err(failed)?.remove(id).map_err(failed)?;
        Ok(())
    }

    pub fn add_item(&mut self, item: &Item, archived: bool) -> Result<(), Error> {
        let id = key(item);
        let sealed = self.seal(&id.2.to_be_bytes(), item);
        self.write.open_table(ITEMS).map_err(failed)?.insert(id, sealed.as_slice()).map_err(failed)?;
        if archived { Ok(()) } else { self.not_archived(item) }
    }

    pub fn not_archived(&mut self, item: &Item) -> Result<(), Error> {
        self.write.open_table(NOT_ARCHIVED).map_err(failed)?.insert(key(item), ()).map_err(failed)?;
        Ok(())
    }

    pub fn archived(&mut self, item: &Item) -> Result<(), Error> {
        self.write.open_table(NOT_ARCHIVED).map_err(failed)?.remove(key(item)).map_err(failed)?;
        Ok(())
    }
}
