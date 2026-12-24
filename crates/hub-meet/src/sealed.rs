//! Encrypting with a key that both sides have. Browsers can do exactly this kind (AES-256-GCM) by themselves.

use std::fmt;

use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand,
};
use hub_protocol::Bytes;
use zeroize::Zeroizing;

use crate::{MeetError, Result};

#[derive(Clone, PartialEq, Eq)]
pub struct Key(Zeroizing<[u8; 32]>);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key")
    }
}

impl Key {
    pub fn new(key: [u8; 32]) -> Self {
        Self(Zeroizing::new(key))
    }

    /// To give the hub its key.
    pub fn bytes(&self) -> Bytes {
        self.0.to_vec().into()
    }

    pub fn read(bytes: &Bytes) -> Option<Self> {
        Some(Self::new(bytes.as_ref().try_into().ok()?))
    }

    fn cipher(&self) -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &*self.0).expect("the key is 32 bytes"))
    }

    /// `place` says what this is and whom it is for. It only opens with the same one. Nobody says enough in a meeting for
    /// random nonces to repeat.
    pub fn seal(&self, place: &[u8], data: &[u8]) -> Vec<u8> {
        let mut nonce = [0; NONCE_LEN];
        rand::fill(&mut nonce).expect("the system has random numbers");
        let mut sealed = Vec::with_capacity(NONCE_LEN + data.len() + AES_256_GCM.tag_len());
        sealed.extend(nonce);
        sealed.extend_from_slice(data);
        let nonce = Nonce::assume_unique_for_key(nonce);
        let proof = self.cipher().seal_in_place_separate_tag(nonce, Aad::from(place), &mut sealed[NONCE_LEN..]);
        sealed.extend_from_slice(proof.expect("nobody says more than 64 gigabytes at once").as_ref());
        sealed
    }

    pub fn open(&self, place: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
        let (nonce, sealed) = sealed.split_first_chunk::<NONCE_LEN>().ok_or(MeetError::Sealed)?;
        let mut data = sealed.to_vec();
        let opened = self.cipher().open_in_place(Nonce::assume_unique_for_key(*nonce), Aad::from(place), &mut data);
        let length = opened.map_err(|_| MeetError::Sealed)?.len();
        data.truncate(length);
        Ok(data)
    }
}
