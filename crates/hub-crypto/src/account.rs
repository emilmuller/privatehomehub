//! The account key: the root of a user's end-to-end encryption.
//!
//! It is created on the device that creates the account. The hub stores it locked with a key that follows from the
//! password, which the hub never sees. Signing in on another device unlocks it there.

use std::fmt;

use aws_lc_rs::{
    aead::{AES_256_GCM_SIV, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf,
};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{password::ExportKey, secret::random_bytes};

const PURPOSE: &[u8] = b"private home hub account key v1";

#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct AccountKey([u8; 32]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the account key could not be unlocked")]
pub struct UnlockError;

impl fmt::Debug for AccountKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountKey(..)")
    }
}

impl AccountKey {
    pub fn generate() -> Self {
        Self(random_bytes())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, UnlockError> {
        bytes.try_into().map(Self).map_err(|_| UnlockError)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// A key for one purpose. Knowing it does not help to find the others or the account key.
    pub fn derive(&self, purpose: &str) -> Zeroizing<[u8; 32]> {
        let mut bytes = Zeroizing::new([0; 32]);
        hkdf::Salt::new(hkdf::HKDF_SHA512, b"private home hub derived key v1")
            .extract(&self.0)
            .expand(&[purpose.as_bytes()], &AES_256_GCM_SIV)
            .and_then(|okm| okm.fill(bytes.as_mut()))
            .expect("32 bytes is a valid HKDF length");
        bytes
    }

    /// Locks the key for storage on the hub.
    pub fn wrap(&self, export_key: &ExportKey) -> Vec<u8> {
        let nonce: [u8; NONCE_LEN] = random_bytes();
        let mut sealed = self.0.to_vec();
        wrapping_key(export_key)
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(PURPOSE), &mut sealed)
            .expect("32 bytes are never too much to encrypt");
        [nonce.as_slice(), &sealed].concat()
    }

    pub fn unwrap(wrapped: &[u8], export_key: &ExportKey) -> Result<Self, UnlockError> {
        let (nonce, sealed) = wrapped.split_at_checked(NONCE_LEN).ok_or(UnlockError)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| UnlockError)?;
        let mut sealed = Zeroizing::new(sealed.to_vec());
        let key =
            wrapping_key(export_key).open_in_place(nonce, Aad::from(PURPOSE), &mut sealed).map_err(|_| UnlockError)?;
        Self::from_bytes(key)
    }
}

fn wrapping_key(export_key: &ExportKey) -> LessSafeKey {
    let mut bytes = Zeroizing::new([0; 32]);
    hkdf::Salt::new(hkdf::HKDF_SHA512, b"")
        .extract(export_key)
        .expand(&[PURPOSE], &AES_256_GCM_SIV)
        .and_then(|okm| okm.fill(bytes.as_mut()))
        .expect("32 bytes is a valid HKDF length");
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM_SIV, bytes.as_ref()).expect("the key is 32 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_purpose_has_its_own_key() {
        let key = AccountKey::generate();
        assert_eq!(key.derive("letters"), key.derive("letters"));
        assert_ne!(key.derive("letters"), key.derive("photos"));
        assert_ne!(key.derive("letters"), AccountKey::generate().derive("letters"));
    }

    #[test]
    fn only_the_right_password_unlocks_the_key() {
        let key = AccountKey::generate();
        let export_key = Zeroizing::new(vec![1; 64]);
        let wrapped = key.wrap(&export_key);
        assert_eq!(AccountKey::unwrap(&wrapped, &export_key), Ok(key));
        assert_eq!(AccountKey::unwrap(&wrapped, &Zeroizing::new(vec![2; 64])), Err(UnlockError));
        assert_eq!(AccountKey::unwrap(b"short", &export_key), Err(UnlockError));
    }
}
