//! What a device is called when it is not at home.
//!
//! The network layer knows both ends of a connection by an Ed25519 key. A device gets that from the key it signs its
//! requests with, and somebody with an invitation gets it from the invitation, so there is nothing else to keep. The
//! hub only learns the public half, the name, and lets nobody else get as far as saying a word.

use std::fmt;

use hub_primitives::{derive, ed25519_public, ed25519_sign, ed25519_verify};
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
        Self(derive(b"private home hub away key v1", secret, kind))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// What the hub knows the owner of this key by.
    pub fn name(&self) -> [u8; 32] {
        ed25519_public(&self.0)
    }

    /// Shows to a hub that this is the owner. It has made up `question` just now. Only a page needs this, because
    /// everything else gets to the hub through a network that knows its key.
    pub fn answer(&self, question: &[u8; 32]) -> [u8; 64] {
        ed25519_sign(&self.0, &in_words(question))
    }
}

/// Whether the one with this name has answered.
pub fn is_answer(name: &[u8; 32], question: &[u8; 32], answer: &[u8; 64]) -> bool {
    ed25519_verify(name, &in_words(question), answer).is_ok()
}

fn in_words(question: &[u8; 32]) -> Vec<u8> {
    [b"private home hub web way v1".as_slice(), question].concat()
}

impl fmt::Debug for AwayKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AwayKey(..)")
    }
}
