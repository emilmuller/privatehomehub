use semver::Version;

use crate::TARGET;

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
