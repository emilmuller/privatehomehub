//! The account key: the root of a user's end-to-end encryption.
//!
//! It is created on the device that creates the account. The hub stores it locked with a key that follows from the
//! password, which the hub never sees. Signing in on another device unlocks it there.

use std::fmt;

use hub_primitives::derive;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{locker::Locker, password::ExportKey, secret::random_bytes};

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
        derive(b"private home hub derived key v1", &self.0, purpose.as_bytes())
    }

    /// Locks the key for storage on the hub.
    pub fn wrap(&self, export_key: &ExportKey) -> Vec<u8> {
        wrapping(export_key).seal(PURPOSE, &self.0)
    }

    pub fn unwrap(wrapped: &[u8], export_key: &ExportKey) -> Result<Self, UnlockError> {
        let key = wrapping(export_key).open(PURPOSE, wrapped).map_err(|_| UnlockError)?;
        Self::from_bytes(&Zeroizing::new(key))
    }
}

fn wrapping(export_key: &ExportKey) -> Locker {
    Locker::new(&derive(b"", export_key, PURPOSE))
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
