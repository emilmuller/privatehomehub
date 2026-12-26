//! Sealing data with a key of 256 bits, which a quantum computer cannot guess either.

use hub_primitives::{NONCE, Siv, TAG};

use crate::secret::random_bytes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this cannot be opened with the key")]
pub struct OpenError;

/// Seals and opens with one key.
pub struct Locker(Siv);

impl Locker {
    pub fn new(key: &[u8; 32]) -> Self {
        Self(Siv::new(key))
    }

    /// `place` says where the data belongs. It only opens again with the same one, so nobody can swap two sealed things.
    pub fn seal(&self, place: &[u8], data: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE] = random_bytes();
        let mut sealed = Vec::with_capacity(NONCE + data.len() + TAG);
        sealed.extend_from_slice(&nonce);
        sealed.extend_from_slice(data);
        let tag = self.0.seal(nonce, place, &mut sealed[NONCE..]);
        sealed.extend_from_slice(&tag);
        sealed
    }

    pub fn open(&self, place: &[u8], sealed: &[u8]) -> Result<Vec<u8>, OpenError> {
        let (nonce, sealed) = sealed.split_first_chunk().ok_or(OpenError)?;
        let mut data = sealed.to_vec();
        let length = self.0.open(*nonce, place, &mut data).map_err(|_| OpenError)?.len();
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
