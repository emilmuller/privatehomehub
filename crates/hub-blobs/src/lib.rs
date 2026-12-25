//! Where the bytes live.
//!
//! This crate knows nothing about photos, folders, accounts or databases. It stores
//! sealed (encrypted) files, names them by their content, and copies them to places the
//! family chooses.
//!
//! * [`Key`]: one per audience. The household has one, and so has each person for their
//!   private files. Files are sealed before they are stored, at home as well.
//! * [`Store`]: whole files in one place. Used for main storage and for second copies.
//! * [`Archive`]: bundles for places that are cheap to keep and expensive to read, such
//!   as Amazon Deep Archive.
//! * [`Catalogue`]: copies of the databases, next to the files in either kind of place.
//! * [`Ledger`]: how the parts of the hub that keep files tell the backup which ones.
//! * [`cost`]: what a place costs per month and to restore from, before you choose it.
//!
//! A [`BlobId`] is the fingerprint of the *sealed* bytes. That way copying, checking,
//! repairing and archiving never need a key, so the backup of someone's private files
//! runs without anyone being able to open them.
//!
//! The database that says which file is called what lives in `hub-files`. It also finds
//! duplicates, using [`Stored::content`] within one audience only: noticing across
//! audiences that a file already exists would reveal what someone else keeps.

mod archive;
mod catalogue;
pub mod cost;
mod dav;
mod error;
mod id;
mod key;
mod ledger;
mod place;
mod seal;
mod store;
mod thaw;

pub use archive::{Archive, Candidate, Options, Report, RestorePlan, Tidied};
pub use catalogue::Catalogue;
pub use error::{Error, Result, Trouble};
pub use hub_protocol::{Folder, PlaceConfig, S3, Secret, WebDav};
pub use id::BlobId;
pub use key::Key;
pub use ledger::{Inventory, Ledger};
pub use place::ByteStream;
pub use store::{Health, Moved, Store, Stored};
pub use thaw::{Speed, Thaw};
