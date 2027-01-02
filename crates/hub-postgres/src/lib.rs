//! The hub's own PostgreSQL.
//!
//! People should be able to run a hub without knowing what a database is, so the server brings one along: it downloads
//! a fixed PostgreSQL version once, checks it against a known fingerprint, keeps its data next to the hub's own files
//! and starts and stops it together with the hub. It only listens on this computer.

mod accounts;
mod engine;
mod install;
mod places;
mod provision;
mod snapshot;
pub mod trash;
mod try_out;

pub use accounts::{AccountDatabase, AccountDatabases, PerAccount};
pub use engine::{Engine, process_in};
pub use places::{Places, deleted};
pub use provision::{Database, close_shared_databases, quote_name, quote_text};
pub use snapshot::Snapshots;
pub use try_out::Contents;
