//! What follows from the code that somebody types.

use argon2::{Algorithm, Argon2, Params, Version};
use hub_crypto::secret::tidy_password;
use hub_primitives::{derive, ed25519_public, sha256};
use iroh::endpoint::Connection;
use zeroize::Zeroizing;

use crate::{ApprovalError, Result};

/// Relays see what the network layer calls the new device, and could try all the codes until one fits. This makes each
/// try cost 64 MiB of memory and a good part of a second, and they only have the few minutes that a code is good for.
const MEMORY: u32 = 64 * 1024;
const PASSES: u32 = 3;

pub struct Key {
    /// The new device is the one who has this.
    pub endpoint: Zeroizing<[u8; 32]>,
    proves: Zeroizing<[u8; 32]>,
}

impl Key {
    pub fn of(code: &str) -> Self {
        let params = Params::new(MEMORY, PASSES, 1, Some(32)).expect("the parameters are valid");
        let mut stretched = Zeroizing::new([0; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(tidy_password(code).as_bytes(), b"private home hub approval v1", &mut *stretched)
            .expect("the lengths are valid");
        let part = |what: &[u8]| derive(b"private home hub approval v1", &*stretched, what);
        Self { endpoint: part(b"endpoint"), proves: part(b"proof") }
    }

    /// What the network layer calls the new device.
    pub fn name(&self) -> [u8; 32] {
        ed25519_public(&self.endpoint)
    }

    /// Shows to the other end of this connection, and to nobody else, that somebody knows the code.
    pub fn proof(&self, connection: &Connection) -> Result<[u8; 32]> {
        let mut only_here = [0; 32];
        connection
            .export_keying_material(&mut only_here, b"private home hub approval v1", b"")
            .map_err(|_| ApprovalError::Gone)?;
        Ok(*derive(b"private home hub approval v1", &*self.proves, &only_here))
    }
}

/// Binds the app to its random number without telling it, before it knows the new device.
pub fn promise(nonce: &[u8; 32]) -> [u8; 32] {
    sha256(&[b"private home hub approval v1".as_slice(), nonce].concat())
}

/// The two digits that both show.
pub fn digits(nonce: &[u8; 32], device: &[u8]) -> String {
    let hash = sha256(&[nonce.as_slice(), device].concat());
    let number = u64::from_be_bytes(*hash.first_chunk().expect("SHA-256 has 32 bytes"));
    format!("{:02}", number % 100)
}
