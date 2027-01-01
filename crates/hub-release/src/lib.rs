//! New versions of the hub and the app.
//!
//! A [`Release`] says what is in a version and names the fingerprint of every [`Package`]. Whoever makes one signs it
//! with a [`ReleaseKey`], and nobody installs anything before [`Sealed::open`] has checked that. So it does not matter
//! where a release comes from: a website, the hub at home or a memory stick. See [`Source`].

//!
//! A page in a browser is always the newest one, so there it only knows where others get the app.

#[cfg(not(target_family = "wasm"))]
mod error;
#[cfg(not(target_family = "wasm"))]
mod key;
#[cfg(not(target_family = "wasm"))]
mod package;
mod place;
#[cfg(not(target_family = "wasm"))]
mod release;
#[cfg(not(target_family = "wasm"))]
mod source;

#[cfg(not(target_family = "wasm"))]
pub use self::{
    error::{Error, Result},
    key::{Fingerprint, ReleaseKey},
    package::{Download, Package, Part, fingerprint, pack, unpack, unpack_from},
    release::{Release, Sealed},
    source::{RELEASE_FILE, Saving, save},
};
pub use place::Source;
pub use semver::Version;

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

/// Where new versions are, unless the hub is told otherwise. `publisher.toml` names the project, and a test can name
/// another place while it builds.
pub const RELEASES: &str = match option_env!("HOMEHUB_RELEASES") {
    Some(place) => place,
    None => env!("HUB_REPOSITORY"),
};

/// Fingerprints of the keys that may sign a release. There can be two for a while, so that one can follow the other.
/// Anyone who signs releases of their own writes theirs into `publisher.toml`, and a test sets `HOMEHUB_RELEASE_KEY`.
///
/// A program without a version of its own was built from source. It can't tell whether a release is older than itself, so
/// it accepts none.
const TRUSTED: &[&str] = match (option_env!("HOMEHUB_VERSION"), option_env!("HOMEHUB_RELEASE_KEY")) {
    (None, _) => &[],
    (_, Some(key)) => &[key],
    (_, None) => &[env!("HUB_RELEASE_KEY")],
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

/// Where people get what goes onto a memory card for a small computer. Whoever builds the app finds all versions there.
pub fn card() -> Option<String> {
    let source: Source = RELEASES.parse().ok()?;
    match source {
        Source::GitHub(url) if !trusts_somebody() => url.join("releases").ok(),
        source => source.card(),
    }
    .map(Into::into)
}

/// What people type on a computer without the app, so that the AI can work there.
pub fn helper_command() -> Option<String> {
    Some(format!("curl -fsSL {} | sh", script("helper.sh")?))
}

/// What an administrator types on a server, so that it becomes the relay of a home. Its address ends in `secret`.
pub fn relay_command(secret: &str) -> Option<String> {
    Some(format!("curl -fsSL {} | sh -s -- --secret={secret}", script("relay.sh")?))
}

fn script(name: &str) -> Option<url::Url> {
    let source: Source = RELEASES.parse().ok()?;
    source.script(name).filter(|_| trusts_somebody())
}

pub fn version() -> Version {
    VERSION.parse().expect("the version of this program is one")
}
