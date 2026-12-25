use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

/// Who may see something. Every kind of thing uses this, so that sharing is the same everywhere.
///
/// It is written as one word, which also works in an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum Audience {
    /// Everyone with an account on this hub.
    #[default]
    Home,
    /// Only whoever asks. Not even the owner of the hub.
    Private,
}

impl fmt::Display for Audience {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Home => f.write_str("home"),
            Self::Private => f.write_str("private"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is home or private")]
pub struct NoAudience;

impl FromStr for Audience {
    type Err = NoAudience;

    fn from_str(name: &str) -> Result<Self, NoAudience> {
        match name {
            "home" => Ok(Self::Home),
            "private" => Ok(Self::Private),
            _ => Err(NoAudience),
        }
    }
}

impl From<Audience> for String {
    fn from(audience: Audience) -> Self {
        audience.to_string()
    }
}

impl TryFrom<String> for Audience {
    type Error = NoAudience;

    fn try_from(name: String) -> Result<Self, NoAudience> {
        name.parse()
    }
}
