//! The cryptography that everything else is built from, in one shape for every place that our code runs in.
//!
//! On computers and phones all of it is AWS-LC. That cannot be built for a browser, so there it is `ring`, and what
//! `ring` lacks: ML-KEM and ML-DSA from `libcrux`, which is proven to do what the standards say, and AES-256-GCM-SIV
//! from RustCrypto. The tests hold both against each other, so what one of them makes the other one understands.
//!
//! This crate knows nothing about hubs. What the parts are used for is up to `hub-crypto`, `hub-tls` and the others.

#[cfg(any(target_family = "wasm", test))]
mod browser;
#[cfg(not(target_family = "wasm"))]
mod native;

#[cfg(target_family = "wasm")]
pub use browser::*;
#[cfg(not(target_family = "wasm"))]
pub use native::*;

/// Something did not fit together: a key is damaged, a signature is wrong, or somebody has changed what was sealed.
/// Which of them it was helps nobody but an attacker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mismatch;

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("it does not fit together")
    }
}

impl std::error::Error for Mismatch {}

pub type Result<T> = std::result::Result<T, Mismatch>;

/// The sizes of ML-DSA-65.
pub const ML_DSA_65_PUBLIC: usize = 1952;
pub const ML_DSA_65_SIGNATURE: usize = 3309;

/// What is added to something sealed.
pub const NONCE: usize = 12;
pub const TAG: usize = 16;

#[cfg(test)]
mod tests;
