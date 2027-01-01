use std::{io, path::PathBuf, str::FromStr};

use url::Url;

/// Where new versions come from. Nobody has to trust it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The releases of a project on GitHub, which keeps all of them.
    GitHub(Url),
    /// Any web server with `release.json` and the packages in one place.
    Web(Url),
    /// The same on a disk or a memory stick.
    Folder(PathBuf),
}

/// The app under the name that people download it by. It puts itself in place when they open it.
const SETUP_FILE: &str = "PrivateHomeHubSetup.exe";
impl FromStr for Source {
    type Err = io::Error;

    fn from_str(place: &str) -> io::Result<Self> {
        match Url::parse(place) {
            Ok(mut url) if matches!(url.scheme(), "http" | "https") => {
                if !url.path().ends_with('/') {
                    url.set_path(&format!("{}/", url.path()));
                }
                let is_project = url.path_segments().is_some_and(|parts| parts.count() == 3);
                Ok(if url.host_str() == Some("github.com") && is_project { Self::GitHub(url) } else { Self::Web(url) })
            }
            // `C:\` looks like an address too.
            _ => Ok(Self::Folder(std::path::absolute(place)?)),
        }
    }
}

impl Source {
    /// What goes onto a memory card, so that a Home Assistant Green starts from it. `image.yml` makes it.
    pub const CARD_FILE: &str = "PrivateHomeHub-HomeAssistantGreen.img.xz";

    /// Where people get the app who do not have it yet. Nothing if that is not a place that others can go to.
    pub fn app(&self) -> Option<Url> {
        self.file(SETUP_FILE)
    }

    /// Where they get what goes onto a memory card.
    pub fn card(&self) -> Option<Url> {
        self.file(Self::CARD_FILE)
    }

    /// One of the scripts that install something on a computer without the app, such as `helper.sh`.
    pub fn script(&self, name: &str) -> Option<Url> {
        self.file(name)
    }

    fn file(&self, name: &str) -> Option<Url> {
        match self {
            Self::GitHub(url) => at(url, &format!("releases/latest/download/{name}")),
            Self::Web(url) => at(url, name),
            Self::Folder(_) => None,
        }
    }

    /// Who hears that somebody asks. `None` for a folder.
    pub fn host(&self) -> Option<&str> {
        match self {
            Self::GitHub(url) | Self::Web(url) => url.host_str(),
            Self::Folder(_) => None,
        }
    }
}

pub(crate) fn at(base: &Url, file: &str) -> Option<Url> {
    base.join(file).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_told_apart() {
        let source = |place: &str| place.parse::<Source>().unwrap();
        assert!(matches!(source("https://github.com/emilmuller/privatehomehub"), Source::GitHub(_)));
        assert!(matches!(source("https://github.com/emilmuller/privatehomehub/"), Source::GitHub(_)));
        assert!(matches!(source("https://example.com/hub"), Source::Web(url) if url.path() == "/hub/"));
        assert!(matches!(source("/media/stick"), Source::Folder(_)));
        assert!(matches!(source(r"C:\releases"), Source::Folder(_)));
        let app = |place: &str| source(place).app().map(String::from);
        let there = "https://github.com/emilmuller/privatehomehub/releases/latest/download/PrivateHomeHubSetup.exe";
        assert_eq!(app("https://github.com/emilmuller/privatehomehub").as_deref(), Some(there));
        assert_eq!(app("https://example.com/hub").as_deref(), Some("https://example.com/hub/PrivateHomeHubSetup.exe"));
        assert_eq!(app("/media/stick"), None);
    }
}
