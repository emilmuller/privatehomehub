//! What is in a stored file, read here and there.

use std::{
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

use bytes::Bytes;
use futures::TryStreamExt;
use hub_blobs::{BlobId, Key};
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, items::blob_id};

/// As much is unsealed at once when something reads bit by bit.
const PIECE: u64 = 1 << 20;

/// A sealed file, of which only the parts that somebody reads are unsealed. A long video or a table of many gigabytes
/// never has to be opened as a whole, or lie around unsealed.
///
/// Code that waits reads it like any other file, see [`Read`]. It must do so where waiting is fine.
pub struct FileReader {
    files: Files,
    id: BlobId,
    key: Key,
    len: u64,
    at: u64,
    /// The last piece that was read, and where it begins.
    piece: Bytes,
    from: u64,
    runtime: Handle,
}

impl Files {
    /// What is in a file, for somebody who may see it.
    pub async fn reader(&self, viewer: &Viewer, id: Uuid) -> Result<FileReader> {
        let item = self.item(viewer, id).await?;
        let (Some(blob), Some(len)) = (&item.blob, item.len) else { return Err(FilesError::NotFound) };
        self.reader_of(blob, item.audience, len).await
    }

    pub(crate) async fn reader_of(&self, blob: &[u8], audience: Uuid, len: i64) -> Result<FileReader> {
        Ok(FileReader {
            files: self.clone(),
            id: blob_id(blob)?,
            key: self.key(audience).await?,
            len: len as u64,
            at: 0,
            piece: Bytes::new(),
            from: 0,
            runtime: Handle::current(),
        })
    }
}

impl FileReader {
    #[expect(clippy::len_without_is_empty, reason = "nobody asks")]
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Some of it. What is past the end is left out.
    pub async fn range(&self, range: Range<u64>) -> Result<Bytes> {
        let range = range.start.min(self.len)..range.end.min(self.len);
        if range.is_empty() {
            return Ok(Bytes::new());
        }
        let content = self.files.0.store.read(&self.id, &self.key, range).await?;
        Ok(content.try_collect::<Vec<Bytes>>().await?.concat().into())
    }

    /// All of it, where it is known to be small.
    pub(crate) fn all(self) -> io::Result<Vec<u8>> {
        self.wait_for(0..self.len).map(Into::into)
    }

    fn wait_for(&self, range: Range<u64>) -> io::Result<Bytes> {
        self.runtime.block_on(self.range(range)).map_err(io::Error::other)
    }
}

impl Read for FileReader {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let end = self.from + self.piece.len() as u64;
        if !(self.from..end).contains(&self.at) {
            if self.at >= self.len {
                return Ok(0);
            }
            self.piece = self.wait_for(self.at..self.at + PIECE)?;
            self.from = self.at;
        }
        let rest = &self.piece[(self.at - self.from) as usize..];
        let count = rest.len().min(into.len());
        into[..count].copy_from_slice(&rest[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for FileReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.len.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}
