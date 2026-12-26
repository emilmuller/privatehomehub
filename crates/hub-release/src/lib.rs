//! New versions of the hub and the app.
//!
//! A [`Release`] says what is in a version and names the fingerprint of every [`Package`]. Whoever makes one signs it
//! with a [`ReleaseKey`], and nobody installs anything before [`Sealed::open`] has checked that. So it does not matter
//! where a release comes from: a website, the hub at home or a memory stick. See [`Source`].

mod key;
mod package;
mod release;
mod source;

use reqwest::Url;

pub use key::{Fingerprint, ReleaseKey};
pub use package::{Download, Package, Part, fingerprint, pack, unpack, unpack_from};
pub use release::{Release, Sealed};
pub use semver::Version;
pub use source::{RELEASE_FILE, Saving, Source, save};

/// The version of this program. The computer that builds a release sets it. Every release is newer than what somebody
/// builds from source, so its installer can replace that.
pub const VERSION: &str = match option_env!("HOMEHUB_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The oldest version that this one can replace, if there is one that it can't. A hub may have been switched off for
/// years, and it takes the versions in between only if a release says so. Whoever removes something that an older hub
/// needs for the update, such as a migration of a database, writes down the last version here that still has it.
pub const FROM: Option<&str> = None;

/// The system this program is built for, such as `aarch64-unknown-linux-gnu`.
pub const TARGET: &str = env!("HUB_TARGET");

/// Where new versions are, unless the hub is told otherwise.
pub const RELEASES: &str = match option_env!("HOMEHUB_RELEASES") {
    Some(place) => place,
    None => "https://github.com/emilmuller/privatehomehub",
};

/// Fingerprints of the keys that may sign a release. There can be two for a while, so that one can follow the other.
/// Anyone who signs releases of their own sets `HOMEHUB_RELEASE_KEY`.
///
/// A program without a version of its own was built from source. It can't tell whether a release is older than itself, so
/// it accepts none.
const TRUSTED: &[&str] = match (option_env!("HOMEHUB_VERSION"), option_env!("HOMEHUB_RELEASE_KEY")) {
    (None, _) => &[],
    (_, Some(key)) => &[key],
    (_, None) => &["1a9c3626f2686449bf6e265e0bc22aa5dc3cc1c7a10a066ca2d43ea754764b3a"],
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

/// What people type on a computer without the app, so that the AI can work there.
pub fn helper_command() -> Option<String> {
    Some(format!("curl -fsSL {} | sh", script("helper.sh")?))
}

/// What an administrator types on a server, so that it becomes the relay of a home. Its address ends in `secret`.
pub fn relay_command(secret: &str) -> Option<String> {
    Some(format!("curl -fsSL {} | sh -s -- --secret={secret}", script("relay.sh")?))
}

fn script(name: &str) -> Option<Url> {
    let source: Source = RELEASES.parse().ok()?;
    source.script(name).filter(|_| trusts_somebody())
}

pub fn version() -> Version {
    VERSION.parse().expect("the version of this program is one")
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this version isn't signed by the makers of Private Home Hub")]
    NotGenuine,
    #[error("the download is damaged")]
    Damaged,
    #[error("there is no package for {TARGET} in this version")]
    NothingForThisSystem,
    #[error("there is no version here yet")]
    Nothing,
    /// This program is too old for the newest version, and the one in between isn't there.
    #[error("version {0} has to be installed first, but it isn't available there")]
    First(Version),
    #[error("the release key is incorrect")]
    Key,
    #[error("updates can't be downloaded: {0}")]
    Web(#[from] reqwest::Error),
    #[error(transparent)]
    Disk(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
