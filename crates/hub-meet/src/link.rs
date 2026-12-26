//! The link to a meeting.

use std::fmt;

use aws_lc_rs::{
    hkdf::{HKDF_SHA384, KeyType, Salt},
    rand,
};
use data_encoding::BASE64URL_NOPAD;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{MeetError, Result, sealed::Key};

/// The first one led to a relay, where the hub and the guest met.
const VERSION: u8 = 2;

#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    /// The page for guests, which the hub offers itself.
    pub page: String,
    pub secret: Zeroizing<[u8; 32]>,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link").field("page", &self.page).finish_non_exhaustive()
    }
}

/// Everything that comes from the secret of a link.
pub struct Keys {
    /// Names the link in the open. Says nothing about the secret.
    pub id: Uuid,
    /// For the hub and the guest.
    pub door: Key,
    /// For the guest and the devices in the chat. The hub never gets it.
    pub room: Key,
}

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

pub(crate) const SALT: &[u8] = b"private home hub, a guest, version 1";

/// Derives a key for one purpose from a secret.
pub(crate) fn derive<const N: usize>(secret: &[&[u8]], purpose: &[&[u8]]) -> [u8; N] {
    let mut key = [0; N];
    let extracted = Salt::new(HKDF_SHA384, SALT).extract(&Zeroizing::new(secret.concat()));
    let expanded = extracted.expand(purpose, Length(N)).expect("the length of a key is always fine");
    expanded.fill(&mut key).expect("it is as long as asked for");
    key
}

pub fn new_secret() -> Zeroizing<[u8; 32]> {
    let mut secret = Zeroizing::new([0; 32]);
    rand::fill(&mut *secret).expect("the system has random numbers");
    secret
}

impl Keys {
    pub fn of(secret: &[u8; 32]) -> Self {
        Self {
            id: Uuid::from_bytes(derive(&[secret], &[b"id"])),
            door: Key::new(derive(&[secret], &[b"door"])),
            room: Key::new(derive(&[secret], &[b"room"])),
        }
    }
}

impl Link {
    pub fn keys(&self) -> Keys {
        Keys::of(&self.secret)
    }

    /// The whole link. A browser keeps what is behind the `#` to itself, so nobody on the way learns the secret.
    pub fn write(&self) -> String {
        let mut bytes = Zeroizing::new(vec![VERSION]);
        bytes.extend_from_slice(&*self.secret);
        format!("{}#{}", self.page, BASE64URL_NOPAD.encode(&bytes))
    }

    pub fn read(text: &str) -> Result<Self> {
        let (page, code) = text.trim().rsplit_once('#').ok_or(MeetError::Link)?;
        let bytes = Zeroizing::new(BASE64URL_NOPAD.decode(code.as_bytes()).map_err(|_| MeetError::Link)?);
        let (&version, secret) = bytes.split_first().ok_or(MeetError::Link)?;
        let secret = secret.try_into().map_err(|_| MeetError::Link)?;
        (version == VERSION)
            .then_some(Self { page: page.into(), secret: Zeroizing::new(secret) })
            .ok_or(MeetError::Link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://example.org/meet/";

    #[test]
    fn a_link_leads_back_to_what_it_was_made_of() {
        let link = Link { page: PAGE.into(), secret: new_secret() };
        let text = link.write();
        assert_eq!(Link::read(&text), Ok(link));
        assert_eq!(text.len(), PAGE.len() + 1 + 44);
        for wrong in [PAGE, "", "https://example.org/meet/#hello", &text[..text.len() - 4]] {
            assert_eq!(Link::read(wrong), Err(MeetError::Link), "{wrong}");
        }
    }

    #[test]
    fn the_hub_cannot_find_the_other_key() {
        let keys = Keys::of(&[1; 32]);
        let sealed = keys.room.seal(b"name", b"Maria");
        assert_eq!(keys.door.open(b"name", &sealed), Err(MeetError::Sealed));
        assert_eq!(Keys::of(&[1; 32]).room.open(b"name", &sealed).unwrap(), b"Maria");
        assert_ne!(Keys::of(&[2; 32]).id, keys.id);
    }
}
