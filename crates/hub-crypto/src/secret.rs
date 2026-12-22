//! Random secrets and the hashes the hub stores instead of them.

use aws_lc_rs::{digest, rand};
use data_encoding::BASE64URL_NOPAD;

/// Fills an array with random bytes from the operating system.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    // Failure would mean the operating system has no randomness left to give. Nothing safe can follow that.
    rand::fill(&mut bytes).expect("the operating system provides random numbers");
    bytes
}

/// A new secret with 256 bits of randomness, as text.
pub fn new_secret() -> String {
    BASE64URL_NOPAD.encode(&random_bytes::<32>())
}

/// What the hub stores for a secret from [`new_secret`]. The secrets are random, so a plain hash cannot be reversed.
pub fn hash_secret(secret: &str) -> [u8; 32] {
    sha256(secret.as_bytes())
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, bytes).as_ref().try_into().expect("SHA-256 is 32 bytes")
}
