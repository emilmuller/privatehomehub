//! Signing in on one device by approving it on another, where somebody is signed in already.
//!
//! The new device, such as a browser on somebody else's computer, shows a code, and somebody types it into the app. Both
//! work out the same two things from it: what the hub finds the new device by, and a key that only the two of them have.
//! With that the app seals the account key, so that the hub can pass it on and cannot open it.

use argon2::{Algorithm, Argon2, Params, Version};
use hub_primitives::derive;
use zeroize::Zeroizing;

use crate::{
    account::AccountKey,
    locker::{Locker, OpenError},
    secret::{new_code, tidy_password},
};

/// Whoever knows the hub from inside could try all the codes until one fits. This makes each try cost 64 MiB of memory
/// and a good part of a second.
const MEMORY: u32 = 64 * 1024;
const PASSES: u32 = 3;

const PURPOSE: &[u8] = b"private home hub approval v2";

/// What follows from a code.
pub struct Approval {
    id: [u8; 32],
    locker: Locker,
}

impl Approval {
    /// Makes a code for people to type.
    pub fn new() -> (String, Self) {
        let code = new_code();
        let approval = Self::of(&code);
        (code, approval)
    }

    /// Takes a good part of a second.
    pub fn of(code: &str) -> Self {
        let params = Params::new(MEMORY, PASSES, 1, Some(32)).expect("the parameters are valid");
        let mut stretched = Zeroizing::new([0; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(tidy_password(code).as_bytes(), PURPOSE, &mut *stretched)
            .expect("the lengths are valid");
        Self { id: *derive(PURPOSE, &*stretched, b"id"), locker: Locker::new(&derive(PURPOSE, &*stretched, b"key")) }
    }

    /// What the hub knows it by.
    pub fn id(&self) -> &[u8; 32] {
        &self.id
    }

    pub fn seal(&self, key: &AccountKey) -> Vec<u8> {
        self.locker.seal(&self.id, key.as_bytes())
    }

    pub fn open(&self, sealed: &[u8]) -> Result<AccountKey, OpenError> {
        let key = Zeroizing::new(self.locker.open(&self.id, sealed)?);
        AccountKey::from_bytes(&key).map_err(|_| OpenError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_has_the_code_gets_the_key() {
        let (code, shown) = Approval::new();
        let typed = Approval::of(&format!(" {} ", code.to_uppercase().replace('-', " ")));
        assert_eq!(shown.id(), typed.id());
        let key = AccountKey::generate();
        assert_eq!(shown.open(&typed.seal(&key)).unwrap().as_bytes(), key.as_bytes());
        let other = Approval::of("aaaa-aaaa");
        assert_ne!(other.id(), shown.id());
        assert!(other.open(&typed.seal(&key)).is_err());
    }
}
