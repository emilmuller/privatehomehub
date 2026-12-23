use std::{fmt, str::FromStr};

use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};

use crate::{HubKey, Place};

const PREFIX: &str = "homehub://join/";

/// A link that lets someone set up a hub, join it, or choose a new password.
///
/// It carries the hub's key, so the very first connection is already protected against someone pretending to be the
/// hub. Whoever holds the link can use it once, so it should be treated like a password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubLink {
    /// Places to try, as `host:port`. The key decides which answer is genuine, so guesses are harmless.
    #[serde(rename = "a")]
    pub addresses: Vec<String>,
    #[serde(rename = "k")]
    pub hub_key: HubKey,
    /// The single use secret.
    #[serde(rename = "s")]
    pub secret: String,
    /// Where the hub is found from elsewhere, if its owner wants that.
    #[serde(rename = "p", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("this is not a Home Hub link")]
pub struct LinkError;

impl fmt::Display for HubLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let json = serde_json::to_vec(self).map_err(|_| fmt::Error)?;
        write!(f, "{PREFIX}{}", BASE64URL_NOPAD.encode(&json))
    }
}

impl fmt::Debug for HubLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubLink")
            .field("addresses", &self.addresses)
            .field("hub_key", &self.hub_key)
            .finish_non_exhaustive()
    }
}

impl FromStr for HubLink {
    type Err = LinkError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // Chat apps and terminals like to wrap long links, so white space inside is ignored.
        let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let payload = text.strip_prefix(PREFIX).ok_or(LinkError)?;
        let json = BASE64URL_NOPAD.decode(payload.as_bytes()).map_err(|_| LinkError)?;
        let link: Self = serde_json::from_slice(&json).map_err(|_| LinkError)?;
        if link.addresses.is_empty() || link.secret.is_empty() { Err(LinkError) } else { Ok(link) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_survives_being_wrapped_by_a_chat_app() {
        let link = HubLink {
            addresses: vec!["192.168.1.20:7443".into()],
            hub_key: HubKey([7; 32]),
            secret: "s3cret".into(),
            place: None,
        };
        let text = link.to_string();
        let wrapped = format!("  {}\n  {}  ", &text[..40], &text[40..]);
        assert_eq!(wrapped.parse(), Ok(link));
    }

    #[test]
    fn other_text_is_not_a_link() {
        assert_eq!("https://example.com".parse::<HubLink>(), Err(LinkError));
        assert_eq!("homehub://join/AAAA".parse::<HubLink>(), Err(LinkError));
    }
}
