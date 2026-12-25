//! What this computer remembers between two starts: what the hub has, and how everything was when both were the same.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};

use hub_client::protocol::{Tree, TreeItem, TreeSpace};
use redb::{Database, DatabaseError, ReadableDatabase, ReadableTable, StorageError, TableDefinition};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    place::{Node, Spot, Tag, fitting, parent_of},
    plan::Placed,
};

const ITEMS: TableDefinition<u128, &[u8]> = TableDefinition::new("items");
const PLACED: TableDefinition<&str, &[u8]> = TableDefinition::new("placed");
const FACTS: TableDefinition<&str, &str> = TableDefinition::new("facts");

#[derive(Debug, thiserror::Error)]
#[error("what this computer remembers about the files cannot be read or written: {0}")]
pub struct BooksError(String);

macro_rules! from {
    ($($error:ty),*) => {
        $(impl From<$error> for BooksError {
            fn from(error: $error) -> Self {
                Self(error.to_string())
            }
        })*
    };
}
from!(
    redb::DatabaseError,
    redb::TransactionError,
    redb::TableError,
    redb::StorageError,
    redb::CommitError,
    serde_json::Error
);

type Result<T> = std::result::Result<T, BooksError>;

#[derive(Serialize, Deserialize)]
struct Row {
    parent: String,
    name: String,
    #[serde(default)]
    key: u64,
    revision: u64,
    /// The whole tag, because it knows how to write a content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_newer: bool,
}

pub struct Books {
    file: Database,
    pub items: HashMap<Uuid, TreeItem>,
    /// Who this person shares files with, and the names of the folders for that.
    pub spaces: Vec<TreeSpace>,
    pub placed: HashMap<Node, Placed>,
    pub cursor: Option<String>,
}

impl Books {
    /// The books about the folder with this key. If they are about another one, or make no sense, they begin anew:
    /// what is missing in a folder that they are not about was not deleted by anybody.
    pub fn open(path: &Path, folder: u64) -> Result<Self> {
        let error = match Database::create(path) {
            Ok(file) => match Self::read(file, folder) {
                Ok(books) => return Ok(books),
                Err(error) => error,
            },
            // Somebody else is still writing in them, or the disk does not work. They may be fine.
            Err(error) if !is_nonsense(&error) => return Err(error.into()),
            Err(error) => error.into(),
        };
        tracing::warn!(%error, "what was remembered about the files makes no sense, so everything is compared anew");
        let aside = path.with_extension("broken");
        fs::rename(path, aside).map_err(|error| BooksError(error.to_string()))?;
        Self::read(Database::create(path)?, folder)
    }

    /// Before the folder goes away, so that nobody takes what is missing in it for deleted.
    pub fn burn(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn read(file: Database, folder: u64) -> Result<Self> {
        let folder = folder.to_string();
        let write = file.begin_write()?;
        let is_ours = write.open_table(FACTS)?.get("folder")?.is_some_and(|it| it.value() == folder);
        if !is_ours {
            write.delete_table(ITEMS)?;
            write.delete_table(PLACED)?;
            write.delete_table(FACTS)?;
            write.open_table(FACTS)?.insert("folder", folder.as_str())?;
        }
        write.open_table(ITEMS)?;
        write.open_table(PLACED)?;
        write.commit()?;
        let read = file.begin_read()?;
        let mut items = HashMap::new();
        for row in read.open_table(ITEMS)?.iter()? {
            let (id, item) = row?;
            items.insert(Uuid::from_u128(id.value()), serde_json::from_slice(item.value())?);
        }
        let mut placed = HashMap::new();
        for row in read.open_table(PLACED)?.iter()? {
            let (node, row) = row?;
            let row: Row = serde_json::from_slice(row.value())?;
            let bad = |()| BooksError("a row makes no sense".into());
            let content = row.tag.map(|tag| tag.parse::<Tag>()).transpose().map_err(bad)?.and_then(|tag| tag.content);
            let spot = Spot { parent: row.parent.parse().map_err(bad)?, name: row.name };
            let placed_here = Placed { spot, key: row.key, revision: row.revision, content, is_newer: row.is_newer };
            placed.insert(node.value().parse().map_err(bad)?, placed_here);
        }
        let facts = read.open_table(FACTS)?;
        let cursor = facts.get("cursor")?.map(|cursor| cursor.value().to_owned());
        let spaces = match facts.get("spaces")? {
            Some(spaces) => serde_json::from_str(spaces.value())?,
            None => Vec::new(),
        };
        Ok(Self { file, items, spaces, placed, cursor })
    }

    /// Takes over what the hub said. Returns what vanished without a word, because the hub is another one now or was put
    /// back from a backup.
    pub fn learn(&mut self, tree: Tree) -> Result<Vec<Uuid>> {
        let mut gone = tree.gone;
        let mut lost = Vec::new();
        if tree.complete {
            let known: HashSet<Uuid> = tree.items.iter().map(|item| item.id).chain(gone.iter().copied()).collect();
            let missing = self.items.values().filter(|item| !known.contains(&item.id));
            // What belongs to a circle that this person was taken out of is not lost.
            let is_theirs = |item: &&TreeItem| tree.spaces.iter().any(|space| space.space == item.space);
            let (theirs, others): (Vec<_>, Vec<_>) = missing.partition(is_theirs);
            lost.extend(theirs.iter().map(|item| item.id));
            gone.extend(theirs.into_iter().chain(others).map(|item| item.id));
        }
        let write = self.file.begin_write()?;
        {
            let mut table = write.open_table(ITEMS)?;
            for id in &gone {
                table.remove(id.as_u128())?;
            }
            for item in &tree.items {
                table.insert(item.id.as_u128(), serde_json::to_vec(item)?.as_slice())?;
            }
            let mut facts = write.open_table(FACTS)?;
            facts.insert("cursor", tree.cursor.as_str())?;
            facts.insert("spaces", serde_json::to_string(&tree.spaces)?.as_str())?;
        }
        write.commit()?;
        for id in gone {
            self.items.remove(&id);
        }
        self.items.extend(tree.items.into_iter().map(|item| (item.id, item)));
        self.spaces = tree.spaces;
        self.cursor = Some(tree.cursor);
        if let Some(from) = tree.lost_from {
            self.note_newer(from)?;
        }
        Ok(lost)
    }

    /// The hub has lost what happened from this revision on. What is newer here counts as if somebody had done it just
    /// now, so that it goes to the hub again.
    fn note_newer(&mut self, lost_from: u64) -> Result<()> {
        let mut newer = Vec::new();
        for (node, placed) in &self.placed {
            let Node::Item(id) = node else { continue };
            let Some(item) = self.items.get(id).filter(|_| placed.revision >= lost_from) else { continue };
            let spot = Spot { parent: parent_of(item, &self.items), name: fitting(&item.name) };
            newer.push((*node, Placed { spot, is_newer: true, ..placed.clone() }));
        }
        self.note(newer, &[])
    }

    pub fn note(&mut self, settled: Vec<(Node, Placed)>, forgotten: &[Node]) -> Result<()> {
        if settled.is_empty() && forgotten.is_empty() {
            return Ok(());
        }
        let write = self.file.begin_write()?;
        {
            let mut table = write.open_table(PLACED)?;
            for node in forgotten {
                table.remove(node.to_string().as_str())?;
            }
            for (node, placed) in &settled {
                let tag = placed.content.map(|content| Tag { node: *node, content: Some(content) }.to_string());
                let spot = &placed.spot;
                let row = Row {
                    parent: spot.parent.to_string(),
                    name: spot.name.clone(),
                    key: placed.key,
                    revision: placed.revision,
                    tag,
                    is_newer: placed.is_newer,
                };
                table.insert(node.to_string().as_str(), serde_json::to_vec(&row)?.as_slice())?;
            }
        }
        write.commit()?;
        for node in forgotten {
            self.placed.remove(node);
        }
        self.placed.extend(settled);
        Ok(())
    }

    #[cfg(feature = "pretend")]
    pub fn in_memory(bytes: std::sync::Arc<redb::backends::InMemoryBackend>, folder: u64) -> Result<Self> {
        Self::read(Database::builder().create_with_backend(Shared(bytes))?, folder)
    }
}

/// Whether what is in the file cannot be books.
fn is_nonsense(error: &DatabaseError) -> bool {
    match error {
        DatabaseError::UpgradeRequired(_) | DatabaseError::RepairAborted => true,
        DatabaseError::Storage(StorageError::Corrupted(_)) => true,
        DatabaseError::Storage(StorageError::Io(error)) => error.kind() == io::ErrorKind::InvalidData,
        _ => false,
    }
}

/// Lets a test open the same books again after something crashed.
#[cfg(feature = "pretend")]
#[derive(Debug)]
struct Shared(std::sync::Arc<redb::backends::InMemoryBackend>);

#[cfg(feature = "pretend")]
impl redb::StorageBackend for Shared {
    fn len(&self) -> std::result::Result<u64, redb::BackendError> {
        self.0.len()
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> std::result::Result<(), redb::BackendError> {
        self.0.read(offset, out)
    }

    fn set_len(&self, len: u64) -> std::result::Result<(), redb::BackendError> {
        self.0.set_len(len)
    }

    fn sync_data(&self) -> std::result::Result<(), redb::BackendError> {
        self.0.sync_data()
    }

    fn write(&self, offset: u64, data: &[u8]) -> std::result::Result<(), redb::BackendError> {
        self.0.write(offset, data)
    }
}
