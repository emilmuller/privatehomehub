//! Sealing data with a key of 256 bits, which a quantum computer cannot guess either.

use aws_lc_rs::aead::{AES_256_GCM_SIV, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};

use crate::secret::random_bytes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this cannot be opened with the key")]
pub struct OpenError;

/// Seals and opens with one key.
pub struct Locker(LessSafeKey);

impl Locker {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(LessSafeKey::new(UnboundKey::new(&AES_256_GCM_SIV, key).expect("the key is 32 bytes")))
    }

    /// `place` says where the data belongs. It only opens again with the same one, so nobody can swap two sealed things.
    pub fn seal(&self, place: &[u8], data: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE_LEN] = random_bytes();
        let mut sealed = Vec::with_capacity(NONCE_LEN + data.len() + 16);
        sealed.extend_from_slice(&nonce);
        sealed.extend_from_slice(data);
        let tag = self
            .0
            .seal_in_place_separate_tag(Nonce::assume_unique_for_key(nonce), Aad::from(place), &mut sealed[NONCE_LEN..])
            .expect("nobody seals more than 64 gigabytes at once");
        sealed.extend_from_slice(tag.as_ref());
        sealed
    }

    pub fn open(&self, place: &[u8], sealed: &[u8]) -> Result<Vec<u8>, OpenError> {
        let (nonce, sealed) = sealed.split_at_checked(NONCE_LEN).ok_or(OpenError)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| OpenError)?;
        let mut data = sealed.to_vec();
        let length = self.0.open_in_place(nonce, Aad::from(place), &mut data).map_err(|_| OpenError)?.len();
        data.truncate(length);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_with_the_right_key_in_the_right_place() {
        let locker = Locker::new(&[1; 32]);
        let sealed = locker.seal(b"here", b"hello");
        assert_eq!(locker.open(b"here", &sealed).unwrap(), b"hello");
        assert_eq!(locker.open(b"there", &sealed), Err(OpenError));
        assert_eq!(Locker::new(&[2; 32]).open(b"here", &sealed), Err(OpenError));
        assert_eq!(locker.open(b"here", b"short"), Err(OpenError));
    }
}
