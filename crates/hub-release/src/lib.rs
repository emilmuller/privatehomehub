//! New versions of the hub and the app.
//!
//! A [`Release`] says what is in a version and names the fingerprint of every [`Package`]. Whoever makes one signs it
//! with a [`ReleaseKey`], and nobody installs anything before [`Sealed::open`] has checked that. So it does not matter
//! where a release comes from: a website, the hub at home or a memory stick. See [`Source`].

mod key;
mod package;
mod release;
mod source;

pub use key::{Fingerprint, ReleaseKey};
pub use package::{Package, Part, fingerprint, pack, unpack};
pub use release::{Release, Sealed};
pub use semver::Version;
pub use source::{RELEASE_FILE, Source, save};

/// The version of this program. The machine that builds a release says which one it is.
pub const VERSION: &str = match option_env!("HOMEHUB_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The system this program is built for, such as `aarch64-unknown-linux-gnu`.
pub const TARGET: &str = env!("HUB_TARGET");

/// Where new versions are, unless the hub is told otherwise.
pub const RELEASES: &str = match option_env!("HOMEHUB_RELEASES") {
    Some(place) => place,
    None => "https://github.com/emilmuller/privatehomehub",
};

/// Fingerprints of the keys that may sign a release. There can be two for a while, so that one can follow the other.
/// Whoever builds a hub of their own and wants to sign its releases sets `HOMEHUB_RELEASE_KEY`.
const TRUSTED: &[&str] = match option_env!("HOMEHUB_RELEASE_KEY") {
    Some(key) => &[key],
    None => &[],
};

/// Whether this program accepts releases at all.
pub fn trusts_somebody() -> bool {
    !TRUSTED.is_empty()
}

/// Where people get the app who do not have it yet, once there are releases.
pub fn app_for_others() -> Option<String> {
    let source: Source = RELEASES.parse().ok()?;
    source.app().filter(|_| trusts_somebody()).map(Into::into)
}

pub fn version() -> Version {
    VERSION.parse().expect("the version of this program is one")
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this version is not signed by the people who make Private Home Hub")]
    NotGenuine,
    #[error("the download is damaged")]
    Damaged,
    #[error("there is no package for {TARGET} in this version")]
    NothingForThisSystem,
    #[error("there is no version here yet")]
    Nothing,
    #[error("the release key is not right")]
    Key,
    #[error("new versions cannot be downloaded: {0}")]
    Web(#[from] reqwest::Error),
    #[error(transparent)]
    Disk(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
