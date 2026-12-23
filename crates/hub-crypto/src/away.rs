//! What a device is called when it is not at home.
//!
//! The network layer knows both ends of a connection by an Ed25519 key. A device gets that from the key it signs its
//! requests with, and somebody with an invitation gets it from the invitation, so there is nothing else to keep. The
//! hub only learns the public half, the name, and lets nobody else get as far as saying a word.

use std::fmt;

use aws_lc_rs::{
    aead::AES_256_GCM_SIV,
    hkdf,
    signature::{Ed25519KeyPair, KeyPair},
};
use zeroize::Zeroizing;

use crate::device::DeviceKey;

#[derive(Clone, PartialEq, Eq)]
pub struct AwayKey(Zeroizing<[u8; 32]>);

impl AwayKey {
    pub fn of_device(key: &DeviceKey) -> Self {
        Self::from(key.as_bytes(), b"device")
    }

    /// For whoever holds a link with this secret, until they have an account.
    pub fn of_link(secret: &str) -> Self {
        Self::from(secret.as_bytes(), b"link")
    }

    fn from(secret: &[u8], kind: &[u8]) -> Self {
        let mut bytes = Zeroizing::new([0; 32]);
        hkdf::Salt::new(hkdf::HKDF_SHA512, b"private home hub away key v1")
            .extract(secret)
            .expand(&[kind], &AES_256_GCM_SIV)
            .and_then(|okm| okm.fill(bytes.as_mut()))
            .expect("32 bytes is a valid HKDF length");
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// What the hub knows the owner of this key by.
    pub fn name(&self) -> [u8; 32] {
        let pair = Ed25519KeyPair::from_seed_unchecked(self.0.as_slice()).expect("any 32 bytes are a seed");
        pair.public_key().as_ref().try_into().expect("an Ed25519 key is 32 bytes")
    }
}

impl fmt::Debug for AwayKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AwayKey(..)")
    }
}
