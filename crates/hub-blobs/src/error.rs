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
    #[error("the archive belongs to a different key")]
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
    Io(#[from] std::io::Error),
    #[error("index: {0}")]
    Index(#[from] serde_json::Error),
    #[error("network: {0}")]
    Http(#[from] reqwest::Error),
}
