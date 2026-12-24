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

/// Relays that everybody knows, so that a link does not have to spell them out. Links that people have sent already
/// count on the order, so new ones only ever go to the end.
pub const RELAYS: [&str; 4] = [
    "https://euc1-1.relay.n0.iroh.link./",
    "https://use1-1.relay.n0.iroh.link./",
    "https://usw1-1.relay.n0.iroh.link./",
    "https://aps1-1.relay.n0.iroh.link./",
];
/// Another one, which follows as text.
const OWN: u8 = 255;
const VERSION: u8 = 1;

#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    pub secret: Zeroizing<[u8; 32]>,
    /// The key by which the relay knows the hub.
    pub door: [u8; 32],
    /// Where the hub and the guest meet.
    pub relay: String,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link").field("relay", &self.relay).finish_non_exhaustive()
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

    /// The whole link. `page` is the address of the page for guests.
    pub fn write(&self, page: &str) -> String {
        let mut bytes = Zeroizing::new(vec![VERSION]);
        bytes.extend_from_slice(&*self.secret);
        bytes.extend_from_slice(&self.door);
        match RELAYS.iter().position(|relay| *relay == self.relay) {
            Some(known) => bytes.push(known as u8),
            None => {
                bytes.push(OWN);
                bytes.extend_from_slice(self.relay.as_bytes());
            }
        }
        format!("{page}#{}", BASE64URL_NOPAD.encode(&bytes))
    }

    pub fn read(text: &str) -> Result<Self> {
        let (_, code) = text.trim().rsplit_once('#').ok_or(MeetError::Link)?;
        let bytes = Zeroizing::new(BASE64URL_NOPAD.decode(code.as_bytes()).map_err(|_| MeetError::Link)?);
        let (&version, rest) = bytes.split_first().ok_or(MeetError::Link)?;
        let (secret, rest) = rest.split_first_chunk::<32>().ok_or(MeetError::Link)?;
        let (door, rest) = rest.split_first_chunk::<32>().ok_or(MeetError::Link)?;
        let (&relay, own) = rest.split_first().ok_or(MeetError::Link)?;
        let relay = match relay {
            OWN => String::from_utf8(own.to_vec()).map_err(|_| MeetError::Link)?,
            known => RELAYS.get(usize::from(known)).ok_or(MeetError::Link)?.to_string(),
        };
        (version == VERSION)
            .then_some(Self { secret: Zeroizing::new(*secret), door: *door, relay })
            .ok_or(MeetError::Link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://example.org/meet/";

    #[test]
    fn a_link_leads_back_to_what_it_was_made_of() {
        for relay in [RELAYS[2], "http://localhost:3340/"] {
            let link = Link { secret: new_secret(), door: [7; 32], relay: relay.into() };
            assert_eq!(Link::read(&link.write(PAGE)), Ok(link));
        }
        let short = Link { secret: new_secret(), door: [7; 32], relay: RELAYS[0].into() }.write(PAGE);
        assert_eq!(short.len(), PAGE.len() + 1 + 88);
        for wrong in [PAGE, "", "https://example.org/meet/#hello", &short[..short.len() - 4]] {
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
