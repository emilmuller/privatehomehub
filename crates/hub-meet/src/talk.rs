//! What a guest, the hub and the devices tell each other.
//!
//! The connection of a guest can break at any moment, and nobody knows what still got through. So the guest and the hub
//! never say what changed, but always everything that is true now, with a number. They say it again until the other one has
//! heard that number, and forget whatever is older than what they know.

use std::io::Read;

use flate2::{Compression, read::DeflateDecoder, read::DeflateEncoder};
use hub_protocol::Bytes;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{MeetError, Result, sealed::Key};

/// What a guest wants, as the hub sees it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToHub {
    pub number: u32,
    /// The last number that came from the hub.
    #[serde(default)]
    pub heard: u32,
    /// Asks to join. This is a [`Visitor`], sealed for the devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visitor: Option<Bytes>,
    /// Wants to connect, once they were let in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<Join>,
    /// They hung up, or do not want to join any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaves: bool,
    /// Their page was closed. It may only be loaded again, so what was decided about them still holds for a moment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closes: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Join {
    /// By this, the others find the sound and the pictures of the guest. New for every try to connect.
    pub part: Bytes,
    /// What `hub_line::browser::Offer` is.
    pub offer: serde_json::Value,
}

/// How far a guest is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The link does not work yet.
    Early,
    /// They can ask to join.
    #[default]
    Open,
    /// They asked, and nobody has answered yet.
    Waiting,
    Admitted,
    Denied,
    /// Somebody removed them from the call.
    Removed,
    /// There are too many people in the call already.
    Full,
    /// The call ended while they were in it.
    Ended,
    /// The link does not work any more, or never did.
    Expired,
}

/// What the hub tells a guest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToGuest {
    pub number: u32,
    pub heard: u32,
    pub stage: Stage,
    /// Whether somebody is in the call.
    #[serde(default)]
    pub is_running: bool,
    /// When the link begins to work, in seconds since 1970, if it does not yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<i64>,
    /// When the next meeting starts, a little later than that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<i64>,
    /// A [`Card`], sealed by the device that made the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Bytes>,
    /// Servers that tell the browser how it looks from outside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
    /// A [`Room`], sealed by a device for this guest alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<Bytes>,
}

/// How to reach the hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// Which [`Join`] this is for.
    pub part: Bytes,
    pub sdp: String,
}

/// What a guest sees before they join.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub title: String,
    /// Who invites.
    pub host: String,
}

/// What a guest lets the others hear and see.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gives {
    pub voice: bool,
    pub camera: bool,
    pub screen: bool,
}

/// Who a guest says they are. Nobody has checked that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visitor {
    pub name: String,
    /// What to encrypt a [`Room`] with, see [`crate::kem`].
    pub key: Bytes,
    /// The same as in [`Join`]. `None` until they connect.
    #[serde(default)]
    pub part: Option<Bytes>,
    #[serde(default)]
    pub gives: Gives,
    /// The ways of compressing pictures that their browser can open, by the names of `hub_video::Coding`.
    #[serde(default)]
    pub opens: Vec<String>,
}

/// The call, as somebody has to know it to take part.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    pub title: String,
    /// Which key of the call this is. There is a new one whenever somebody comes or goes.
    pub epoch: u8,
    pub key: Bytes,
    pub people: Vec<Person>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub part: Bytes,
    pub name: String,
    /// The same for all devices of one person.
    pub who: Uuid,
    #[serde(default)]
    pub is_guest: bool,
    pub gives: Gives,
}

/// Nothing that somebody says is larger, once it is unpacked.
const MOST: u64 = 512 * 1024;
const VERSION: u8 = 1;

fn pack<T: Serialize>(what: &T) -> Vec<u8> {
    let text = serde_json::to_vec(what).expect("plain data");
    let mut packed = Vec::new();
    DeflateEncoder::new(&text[..], Compression::best()).read_to_end(&mut packed).expect("memory does not fail");
    packed
}

fn unpack<T: DeserializeOwned>(packed: &[u8]) -> Result<T> {
    let mut text = Vec::new();
    let read = DeflateDecoder::new(packed).take(MOST).read_to_end(&mut text);
    read.ok().and_then(|_| serde_json::from_slice(&text).ok()).ok_or(MeetError::Unknown)
}

fn seal<T: Serialize>(key: &Key, place: &[&[u8]], what: &T) -> Vec<u8> {
    key.seal(&place.concat(), &pack(what))
}

fn open<T: DeserializeOwned>(key: &Key, place: &[&[u8]], sealed: &[u8]) -> Result<T> {
    unpack(&key.open(&place.concat(), sealed)?)
}

/// What travels between the two. `guest` is the key by which the hub knows the browser.
fn packet(link: Uuid, sealed: Vec<u8>) -> Vec<u8> {
    [&[VERSION], &link.as_bytes()[..], &sealed].concat()
}

/// Which link a packet belongs to, and what is sealed in it.
pub fn read_packet(packet: &[u8]) -> Option<(Uuid, &[u8])> {
    let (&[version], rest) = packet.split_first_chunk::<1>()?;
    let (link, sealed) = rest.split_first_chunk::<16>()?;
    (version == VERSION).then_some((Uuid::from_bytes(*link), sealed))
}

impl ToHub {
    pub fn seal(&self, link: Uuid, door: &Key, guest: &[u8; 32]) -> Vec<u8> {
        packet(link, seal(door, &[b"to the hub", guest], self))
    }

    pub fn open(door: &Key, guest: &[u8; 32], sealed: &[u8]) -> Result<Self> {
        open(door, &[b"to the hub", guest], sealed)
    }
}

impl ToGuest {
    pub fn seal(&self, link: Uuid, door: &Key, guest: &[u8; 32]) -> Vec<u8> {
        packet(link, seal(door, &[b"to the guest", guest], self))
    }

    pub fn open(door: &Key, guest: &[u8; 32], sealed: &[u8]) -> Result<Self> {
        open(door, &[b"to the guest", guest], sealed)
    }
}

impl Card {
    pub fn seal(&self, room: &Key) -> Bytes {
        seal(room, &[b"card"], self).into()
    }

    pub fn open(room: &Key, sealed: &Bytes) -> Result<Self> {
        open(room, &[b"card"], sealed.as_ref())
    }
}

impl Visitor {
    /// `guest` is how the hub knows them, see [`guest_id`].
    pub fn seal(&self, room: &Key, guest: Uuid) -> Bytes {
        seal(room, &[b"visitor", guest.as_bytes()], self).into()
    }

    pub fn open(room: &Key, guest: Uuid, sealed: &Bytes) -> Result<Self> {
        open(room, &[b"visitor", guest.as_bytes()], sealed.as_ref())
    }

    /// Stands for this guest with this key. Whoever lets them in means the key as well, so nobody can exchange it
    /// afterwards.
    pub fn mark(&self, guest: Uuid) -> Uuid {
        Uuid::from_bytes(crate::link::derive(&[guest.as_bytes(), self.key.as_ref()], &[b"mark"]))
    }
}

impl Room {
    pub fn seal(&self, visitor: &Visitor, room: &Key, guest: Uuid) -> Result<Bytes> {
        let place = [&b"room"[..], guest.as_bytes()].concat();
        Ok(crate::kem::seal_for(visitor.key.as_ref(), room, &place, &pack(self))?.into())
    }
}

/// The number of a guest. It comes from the key by which the hub knows their browser, so nobody can take that of another
/// one.
pub fn guest_id(link: Uuid, guest: &[u8; 32]) -> Uuid {
    Uuid::from_bytes(crate::link::derive(&[link.as_bytes(), guest], &[b"guest"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Keys, link::new_secret};

    #[test]
    fn only_the_right_ones_hear_it() {
        let keys = Keys::of(&new_secret());
        let (guest, other) = ([1; 32], [2; 32]);
        let said = ToHub { number: 3, leaves: true, ..ToHub::default() };
        let packet = said.seal(keys.id, &keys.door, &guest);
        let (link, sealed) = read_packet(&packet).unwrap();
        assert_eq!(link, keys.id);
        assert_eq!(ToHub::open(&keys.door, &guest, sealed).unwrap(), said);
        // Neither in the name of another guest, nor back to the one who said it.
        assert_eq!(ToHub::open(&keys.door, &other, sealed), Err(MeetError::Sealed));
        assert_eq!(ToGuest::open(&keys.door, &guest, sealed), Err(MeetError::Sealed));
        assert_eq!(read_packet(b"short"), None);
    }

    #[test]
    fn something_small_does_not_become_huge() {
        let bomb = pack(&"a".repeat(MOST as usize + 1));
        assert!(bomb.len() < 2000);
        assert_eq!(unpack::<String>(&bomb), Err(MeetError::Unknown));
    }

    #[test]
    fn guests_do_not_hide_their_names_from_the_family() {
        let keys = Keys::of(&new_secret());
        let guest = guest_id(keys.id, &[1; 32]);
        let visitor = Visitor {
            name: "Maria".into(),
            key: vec![1, 2].into(),
            part: None,
            gives: Gives { voice: true, ..Gives::default() },
            opens: vec!["h264".into()],
        };
        let sealed = visitor.seal(&keys.room, guest);
        assert_eq!(Visitor::open(&keys.room, guest, &sealed), Ok(visitor));
        assert_eq!(Visitor::open(&keys.room, Uuid::nil(), &sealed), Err(MeetError::Sealed));
        let visitor = Visitor::open(&keys.room, guest, &sealed).unwrap();
        assert_ne!(visitor.mark(guest), Visitor { key: vec![1, 3].into(), ..visitor.clone() }.mark(guest));
    }
}
