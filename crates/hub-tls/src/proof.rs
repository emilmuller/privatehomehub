use hub_primitives::{ML_DSA_65_PUBLIC, ml_dsa_65_verify};
use hub_protocol::HubKey;

use crate::fingerprint;

/// What a certificate writes in front of an ML-DSA-65 key to say what kind of key it is.
const KIND: [u8; 22] = [
    0x30, 0x82, 0x07, 0xb2, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x12, 0x03, 0x82,
    0x07, 0xa1, 0x00,
];

/// A message was signed by a hub.
pub struct Proof {
    pub key: Vec<u8>,
    pub signature: Vec<u8>,
}

impl Proof {
    /// The hub that signed `message`, or nothing if none did.
    pub fn of(&self, message: &[u8]) -> Option<HubKey> {
        ml_dsa_65_verify(&self.key, message, &self.signature).ok()?;
        debug_assert_eq!(self.key.len(), ML_DSA_65_PUBLIC);
        Some(fingerprint(&[KIND.as_slice(), &self.key].concat()))
    }
}
