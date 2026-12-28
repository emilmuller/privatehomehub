use std::{fmt, str::FromStr};

use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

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
    /// The recovery code, if it is a link for somebody who gets back into their account with one. The hub never hears it,
    /// and `secret` only shows that they have it.
    #[serde(rename = "r", default, skip_serializing_if = "Option::is_none")]
    pub recovery_code: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("this isn't a Home Hub link")]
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
        let link: Self = find_link(text, PREFIX).ok_or(LinkError)?;
        if link.addresses.is_empty() || link.secret.is_empty() { Err(LinkError) } else { Ok(link) }
    }
}

/// Finds what is in a link, in a whole message too, because that is what people copy.
pub(crate) fn find_link<T: DeserializeOwned>(text: &str, prefix: &str) -> Option<T> {
    let rest = &text[text.find(prefix)? + prefix.len()..];
    let is_code = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let read = |code: String| serde_json::from_slice(&BASE64URL_NOPAD.decode(code.as_bytes()).ok()?).ok();
    // Either it ends at the first space, or something has wrapped it, as chat apps and terminals like to do.
    read(rest.chars().take_while(is_code).collect())
        .or_else(|| read(rest.chars().filter(|c| !c.is_whitespace()).take_while(is_code).collect()))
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
            recovery_code: None,
        };
        let text = link.to_string();
        let wrapped = format!("  {}\n  {}  ", &text[..40], &text[40..]);
        assert_eq!(wrapped.parse().as_ref(), Ok(&link));
        assert_eq!(format!("Come in! 1. Get the app 2. Paste this: {text} See you").parse(), Ok(link));
    }

    #[test]
    fn other_text_is_not_a_link() {
        assert_eq!("https://example.com".parse::<HubLink>(), Err(LinkError));
        assert_eq!("homehub://join/AAAA".parse::<HubLink>(), Err(LinkError));
    }
}
