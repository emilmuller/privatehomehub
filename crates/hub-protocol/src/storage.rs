//! Places that hold files, and the copies a hub keeps there.

use std::{fmt, path::PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::HubKey;

/// A place that can hold files.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlaceConfig {
    /// A folder on a disk in the home.
    Folder(Folder),
    /// Amazon S3 or any service that speaks its protocol: Backblaze B2, Cloudflare R2,
    /// Wasabi, Hetzner, MinIO and many more.
    S3(S3),
    /// For example a Hetzner Storage Box or a NAS.
    WebDav(WebDav),
}

impl PlaceConfig {
    /// Whether files must be thawed for hours before they can be read.
    pub fn is_frozen(&self) -> bool {
        matches!(self, Self::S3(s3) if s3.is_frozen())
    }

    /// Whether both are the same place, even if the way to sign in there has changed.
    pub fn is_same_as(&self, other: &Self) -> bool {
        let same = |one: &str, other: &str| one.trim_matches('/') == other.trim_matches('/');
        match (self, other) {
            (Self::Folder(one), Self::Folder(other)) => one.path == other.path,
            (Self::S3(one), Self::S3(other)) => {
                one.endpoint == other.endpoint && one.bucket == other.bucket && same(&one.prefix, &other.prefix)
            }
            (Self::WebDav(one), Self::WebDav(other)) => same(&one.url, &other.url) && same(&one.prefix, &other.prefix),
            _ => false,
        }
    }
}

/// Says where it is, without anything secret.
impl fmt::Display for PlaceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Folder(folder) => folder.path.display().fmt(f),
            Self::S3(s3) => {
                write!(f, "{} at {} in {}", s3.bucket, s3.endpoint.as_deref().unwrap_or("Amazon"), s3.region)
            }
            Self::WebDav(dav) => dav.url.fmt(f),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Folder {
    pub path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct S3 {
    /// Leave out for Amazon.
    #[serde(default)]
    pub endpoint: Option<String>,
    pub region: String,
    pub bucket: String,
    /// A folder inside the bucket.
    #[serde(default)]
    pub prefix: String,
    pub access_key_id: String,
    pub secret_access_key: Secret,
    /// For example `DEEP_ARCHIVE`. Leave out for the service's normal storage.
    #[serde(default)]
    pub storage_class: Option<String>,
}

impl S3 {
    /// Whether files must be thawed for hours before they can be read.
    pub fn is_frozen(&self) -> bool {
        matches!(self.storage_class.as_deref(), Some("DEEP_ARCHIVE" | "GLACIER"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebDav {
    pub url: String,
    pub username: String,
    pub password: Secret,
    #[serde(default)]
    pub prefix: String,
}

/// A password that does not end up in logs.
#[derive(Clone, Serialize, Deserialize, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("hidden")
    }
}

/// Where the hub should keep a copy of everything.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewBackup {
    pub name: String,
    pub place: PlaceConfig,
}

/// A copy of everything, and how it is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    pub id: Uuid,
    pub name: String,
    /// What to show about the place, without anything secret.
    pub place: String,
    /// Files come back only after hours and for a fee.
    pub frozen: bool,
    /// On a disk of the computer the hub runs on. Anywhere else survives a fire, too.
    pub on_a_disk: bool,
    /// On the very disk the hub is on. If that breaks, both are gone.
    pub beside_the_hub: bool,
    #[serde(flatten)]
    pub state: BackupState,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupState {
    /// When everything was last found to be copied.
    pub succeeded_at: Option<Timestamp>,
    /// What went wrong since.
    pub problem: Option<String>,
    /// This hub was restored from the backup in this place. It only writes there from this moment on, once it is certain
    /// that the hub before it is gone.
    pub waits_until: Option<Timestamp>,
    /// When names, accounts, calendars and all other databases were last copied.
    pub databases_at: Option<Timestamp>,
    pub files: u64,
    pub bytes: u64,
    /// Files that are not there yet. Some are too new for a frozen place, or still lack company for a bundle.
    pub waiting: u64,
    /// The last time the hub restored this backup next to itself, to find out whether it works.
    pub tested: Option<RestoreTest>,
    /// Why it could not do that when it was time for the next one.
    pub untested: Option<String>,
}

/// What came back in a test, and whether that was everything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreTest {
    pub at: Timestamp,
    /// From when the backup was.
    pub made: Timestamp,
    /// Of all databases, in which every row was read.
    pub tables: u64,
    pub rows: u64,
    /// Only some of them come back in a test.
    pub files: u64,
    #[serde(default)]
    pub problem: Option<String>,
}

/// Where the files themselves are, which all copies are made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilesHome {
    pub name: String,
    /// What to show about the place, without anything secret.
    pub place: String,
    /// In the hub's own folder, as from the start.
    pub own: bool,
    pub on_a_disk: bool,
    /// Some files are still on their way here.
    pub moving: Option<Moving>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Moving {
    /// The name of the place they come from.
    pub from: String,
    /// In bytes, like `total`.
    pub done: u64,
    pub total: u64,
}

/// Another place for the files themselves.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveFiles {
    pub name: String,
    /// `None` is the hub's own folder.
    pub place: Option<PlaceConfig>,
}

/// How the hub's own storage and all its copies are doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupOverview {
    pub home: FilesHome,
    pub running: bool,
    pub files: u64,
    pub bytes: u64,
    /// Files that are damaged or missing at home and could not be repaired from any copy that is quick to read.
    pub lost: u64,
    /// Files are on their way back from a backup, such as after a restore.
    pub returning: Option<Returning>,
    pub backups: Vec<Backup>,
    /// `None` if the hub is older and doesn't know.
    #[serde(default)]
    pub key_copy: Option<KeyCopy>,
}

/// Whether the owner has the recovery key anywhere but on the hub.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyCopy {
    /// When they last showed that they do. `None` if they never did.
    pub saved_at: Option<Timestamp>,
    /// What the backups are called that were added to a service since then. Nobody can sign in there with that copy.
    pub lacks: Vec<String>,
}

impl KeyCopy {
    /// Whether it is enough to restore every backup.
    pub fn is_complete(&self) -> bool {
        self.saved_at.is_some() && self.lacks.is_empty()
    }
}

/// How far the way back is, in files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Returning {
    pub done: u64,
    pub total: u64,
}

/// A backup that a new hub has found on a disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundBackup {
    /// What the disk is called.
    pub disk: String,
    pub folder: PathBuf,
    /// When the newest copy was made.
    pub made: Timestamp,
}

/// Restores a home onto a hub that has no owner yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreHome {
    /// From the setup link.
    pub secret: String,
    pub place: PlaceConfig,
    pub recovery_key: Secret,
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Restored {
    /// When the backup was made. Whatever happened later is missing.
    pub made: Timestamp,
    /// So many newer copies could not be used, because they are damaged.
    pub damaged: u32,
}

/// The hub starts again now, as the one from the backup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoredHome {
    #[serde(flatten)]
    pub restored: Restored,
    /// Who it is from now on. Everyone signs in with the password they had.
    pub hub_key: HubKey,
}

/// What keeping a copy in some place would cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub name: String,
    /// Files come back only after hours and for a fee.
    pub frozen: bool,
    /// Such as USD.
    pub currency: String,
    pub per_month: f64,
    /// Once.
    pub first_upload: f64,
    /// Once, if everything ever has to come back.
    pub full_restore: f64,
}

/// A disk of the computer the hub runs on, as a place for a backup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    pub name: String,
    /// The folder on it that a backup would go into.
    pub folder: PathBuf,
    /// The one that the files themselves would go into.
    pub files: PathBuf,
    pub bytes: u64,
    /// Not known while somebody uses the disk on the hub's computer. The hub takes it from them if it is chosen.
    pub free: Option<u64>,
    /// Can be unplugged.
    pub removable: bool,
    /// The hub itself is on it. If it breaks, both are gone.
    pub holds_the_hub: bool,
}

/// Opens every backup of this hub. Whoever has it can read everything, so it belongs on paper and not in a mail.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryKey {
    pub key: Secret,
    /// Where the backups are, with what it takes to sign in there. Once the hub is gone, nobody else knows.
    #[serde(default)]
    pub places: Vec<NewBackup>,
}

/// Shows that the owner has a copy of the recovery key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyCheck {
    /// The last group of it, or all.
    pub ending: Secret,
}
