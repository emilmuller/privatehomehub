//! Passkeys: signing in with Windows Hello, a phone or a security key in place of the password.
//!
//! A passkey belongs to a name that looks like a website. A hub at home has none, and one that changes with every hub
//! would keep a phone app from ever using it, so all hubs share [`RP_ID`]. Which hub somebody signs in to is part of
//! what the passkey signs, see [`origin`], so that no hub can pass on what was meant for another.
//!
//! A browser on a computer that nobody has used before does not know any hub, and people should not have to type an
//! address there. So a passkey also says which hub it is for, see [`Whose`], and a [`BrowserLogin`] needs no question
//! from the hub before it.
//!
//! The account key stays out of the hub's reach here as well. The passkey is asked for a secret that only it can work
//! out (the PRF extension of WebAuthn), and the hub gets the account key locked with that.

use data_encoding::BASE32_NOPAD;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Bytes, HubKey, NewDevice};

/// What passkeys belong to. The phone apps have to be named on this site. Whoever has a passkey needs a new one if this
/// changes.
pub const RP_ID: &str = "emilmuller.github.io";
pub const RP_NAME: &str = "Private Home Hub";
/// What a passkey is asked for its secret with. The same everywhere, because the hub only learns afterwards who it is.
pub const SECRET_FOR: &[u8] = b"private home hub account key v1";

/// Where browsers get the page from which people sign in. This is part of what a passkey signs there.
pub const PAGE_ORIGIN: &str = "https://emilmuller.github.io";
/// Somebody may have to type this on a computer where there is nothing to copy it from.
pub const PAGE: &str = "https://emilmuller.github.io/privatehomehub/";

/// How far the clock of a browser may be from that of the hub.
pub const CLOCKS_AGREE_WITHIN: SignedDuration = SignedDuration::from_mins(10);

/// The hub in the words of WebAuthn. This is part of what a passkey signs.
pub fn origin(hub: &HubKey) -> String {
    format!("https://{}.{RP_ID}", BASE32_NOPAD.encode(&hub.0).to_lowercase())
}

/// What a passkey remembers of whom it is for, and tells whoever may ask it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Whose {
    pub person: Uuid,
    /// What the hub is called on the internet, see [`Place::endpoint`](crate::Place). Missing in passkeys from before
    /// there was a page to sign in on.
    pub hub: Option<[u8; 32]>,
}

impl Whose {
    /// No longer than the 64 bytes that WebAuthn allows.
    pub fn to_bytes(&self) -> Bytes {
        let hub = self.hub.as_ref().map_or(&[][..], |hub| hub);
        Bytes([self.person.as_bytes(), hub].concat())
    }

    pub fn read(user: &[u8]) -> Option<Self> {
        let (person, hub) = user.split_first_chunk()?;
        let hub = if hub.is_empty() { None } else { Some(hub.try_into().ok()?) };
        Some(Self { person: Uuid::from_bytes(*person), hub })
    }
}

/// One that somebody can sign in with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passkey {
    pub id: Uuid,
    pub name: String,
    pub created_at: Timestamp,
    #[serde(default)]
    pub used_at: Option<Timestamp>,
    /// How the passkey itself is called among passkeys.
    pub credential_id: Bytes,
}

/// What a new passkey is made for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPasskeyStarted {
    pub id: Uuid,
    pub challenge: Bytes,
    /// What the passkey should remember of whom it is for, see [`Whose`].
    pub user: Bytes,
    /// What the lists of passkeys show. It says which home, because somebody may have accounts at several.
    pub username: String,
    pub name: String,
    /// Those that this person has already.
    pub known: Vec<Bytes>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPasskeyFinish {
    pub id: Uuid,
    pub name: String,
    pub credential_id: Bytes,
    pub client_data: Bytes,
    pub attestation: Bytes,
    /// Locked with the secret of the passkey.
    pub wrapped_account_key: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenamePasskey {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyLoginStarted {
    pub login_id: Uuid,
    pub challenge: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyLoginFinish {
    pub login_id: Uuid,
    #[serde(flatten)]
    pub answer: PasskeyAnswer,
}

/// Signs in from a browser that the hub does not know.
///
/// The browser learns from the passkey which hub it is for, so it could not ask that hub for a challenge. It makes its
/// own, which only fits its key and the time, see `hub_crypto::passkey::challenge`. Whoever has read this can do nothing
/// with it, because what the hub answers is of no use without that key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserLogin {
    pub at: Timestamp,
    #[serde(flatten)]
    pub answer: PasskeyAnswer,
}

/// The device comes with the answer, because only then the app knows who it is, and which device of theirs this was.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyAnswer {
    pub credential_id: Bytes,
    pub person: Uuid,
    pub client_data: Bytes,
    pub authenticator_data: Bytes,
    pub signature: Bytes,
    pub device: NewDevice,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passkey_says_whose_it_is() {
        for hub in [None, Some([7; 32])] {
            let whose = Whose { person: Uuid::from_u128(1), hub };
            assert!(whose.to_bytes().0.len() <= 64);
            assert_eq!(Whose::read(&whose.to_bytes().0), Some(whose));
        }
        assert_eq!(Whose::read(&[1; 17]), None);
    }

    #[test]
    fn every_hub_has_an_origin_of_its_own() {
        let origin = origin(&HubKey([7; 32]));
        let name = origin.strip_prefix("https://").and_then(|rest| rest.strip_suffix(&format!(".{RP_ID}"))).unwrap();
        // No longer than one part of a name on the internet may be.
        assert!(name.len() <= 63 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{origin}");
        assert_ne!(origin, super::origin(&HubKey([8; 32])));
    }
}
