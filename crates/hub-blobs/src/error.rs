use std::io;

use crate::BlobId;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not stored here")]
    NotFound(BlobId),
    #[error("upload {0} does not exist or was already finished")]
    NoSuchUpload(String),
    #[error("the upload has {have} bytes, but the next piece starts at {offset}")]
    WrongOffset { have: u64, offset: u64 },
    #[error("the content does not match its fingerprint: expected {expected}, got {actual}")]
    Mismatch { expected: BlobId, actual: BlobId },
    #[error("sealed data is damaged, or the key is wrong")]
    Unsealable,
    #[error("that is not a valid key: {0}")]
    BadKey(&'static str),
    #[error("that is not a valid file fingerprint")]
    BadId,
    #[error("this belongs to a different key")]
    WrongKey,
    #[error("this storage class takes hours to read, so it can only hold an archive")]
    TooSlow,
    #[error("{0} bundles must be taken out of the archive before they can be read")]
    Frozen(usize),
    #[error("the storage service refused: {0}")]
    Refused(String),
    #[error("storage service: {0}")]
    Service(#[from] opendal::Error),
    #[error("disk: {0}")]
    Io(#[from] io::Error),
    #[error("index: {0}")]
    Index(#[from] serde_json::Error),
    #[error("network: {0}")]
    Http(#[from] reqwest::Error),
}

/// What is wrong with a place, for those who can do something about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Full,
    WriteProtected,
    /// The hub may not write there, or the password of the service is not right.
    NotAllowed,
    /// There is no such disk or bucket.
    Missing,
    /// The disk has failed, or the service cannot be reached.
    NotWorking,
}

impl Trouble {
    /// What is behind an error, if it is about the place and not about what is in it.
    pub fn of(error: &(dyn std::error::Error + 'static)) -> Option<Self> {
        let mut cause = Some(error);
        while let Some(error) = cause {
            if let Some(error) = error.downcast_ref::<opendal::Error>() {
                return Some(match error.kind() {
                    opendal::ErrorKind::PermissionDenied => Self::NotAllowed,
                    opendal::ErrorKind::NotFound | opendal::ErrorKind::ConfigInvalid => Self::Missing,
                    _ => Self::NotWorking,
                });
            }
            if error.is::<reqwest::Error>() {
                return Some(Self::NotWorking);
            }
            if let Some(error) = error.downcast_ref::<io::Error>() {
                return Some(match error.kind() {
                    io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded | io::ErrorKind::FileTooLarge => {
                        Self::Full
                    }
                    io::ErrorKind::ReadOnlyFilesystem => Self::WriteProtected,
                    io::ErrorKind::PermissionDenied => Self::NotAllowed,
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Self::Missing,
                    _ => Self::NotWorking,
                });
            }
            cause = error.source();
        }
        None
    }
}
