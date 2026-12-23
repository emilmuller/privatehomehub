use std::{fmt, str::FromStr};

use data_encoding::{BASE32_NOPAD, BASE64URL_NOPAD};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

/// What identifies a hub: the SHA-256 fingerprint of its permanent public key.
///
/// Apps remember it instead of trusting a certificate authority. Being a fingerprint, it stays short in links and
/// looks the same whatever kind of key the hub has, so a better kind can replace today's without changing any of that.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HubKey(pub [u8; 32]);

impl HubKey {
    /// A short form people can compare by eye, such as `K7QX-2M4P-9RTA-VC3D`.
    pub fn short(&self) -> String {
        let text = BASE32_NOPAD.encode(&self.0[..10]);
        text.as_bytes().chunks(4).map(|part| String::from_utf8_lossy(part)).collect::<Vec<_>>().join("-")
    }
}

impl fmt::Display for HubKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&BASE64URL_NOPAD.encode(&self.0))
    }
}

impl fmt::Debug for HubKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HubKey({self})")
    }
}

impl FromStr for HubKey {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bytes = BASE64URL_NOPAD.decode(text.as_bytes()).map_err(|_| "a hub key must be base64url text")?;
        bytes.try_into().map(Self).map_err(|_| "a hub key must be 32 bytes")
    }
}

impl Serialize for HubKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for HubKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(D::Error::custom)
    }
}
