use std::collections::HashSet;

use futures::future::BoxFuture;

use crate::{BlobId, Candidate};

/// Knows which files in the store are somebody's. Every part of the hub that keeps files there has one, and the
/// backup asks all of them. None of it says what a file is or whose it is.
pub trait Ledger: Send + Sync {
    fn inventory(&self) -> BoxFuture<'_, std::result::Result<Inventory, Box<dyn std::error::Error + Send + Sync>>>;
}

#[derive(Debug, Default)]
pub struct Inventory {
    /// Everything that has to be backed up.
    pub blobs: Vec<Candidate>,
    /// Size of all of it.
    pub bytes: u64,
    /// Files that were deleted on purpose and must not stay in any backup.
    pub deleted: HashSet<BlobId>,
}

impl Inventory {
    pub fn join(mut self, other: Self) -> Self {
        self.blobs.extend(other.blobs);
        self.bytes += other.bytes;
        self.deleted.extend(other.deleted);
        self
    }

    /// Different whenever something was added or deleted. Nothing disappears without being counted as deleted, so
    /// these two numbers never come back.
    pub fn revision(&self) -> String {
        format!("{} {}", self.blobs.len(), self.deleted.len())
    }
}
