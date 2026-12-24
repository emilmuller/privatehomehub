//! A key that only one guest can find out, safe from quantum computers as well.
//!
//! This is X-Wing (draft-connolly-cfrg-xwing-kem): ML-KEM-768 and X25519 at once, so that it holds as long as one of
//! the two does. The chats use the same. The browser makes the pair and the devices use the public half, so only that
//! part is here.

use aws_lc_rs::{
    agreement::{self, EphemeralPrivateKey, UnparsedPublicKey, X25519},
    digest,
    kem::{EncapsulationKey, ML_KEM_768},
    rand::SystemRandom,
};

use crate::{MeetError, Result, link::derive, sealed::Key};

const ML_KEM_PUBLIC: usize = 1184;
/// The size of the public half: that of ML-KEM-768 and 32 bytes for X25519.
pub const PUBLIC: usize = ML_KEM_PUBLIC + 32;
/// What travels in front of something sealed.
const WRAPPED: usize = 1088 + 32;
const LABEL: &[u8] = br"\.//^\";

/// The shared secret and what the other side needs to find it.
fn wrap(public: &[u8]) -> Result<([u8; 32], Vec<u8>)> {
    let (lattice, curve) = public.split_at_checked(ML_KEM_PUBLIC).ok_or(MeetError::Unknown)?;
    let unknown = |_| MeetError::Unknown;
    let (wrapped, first) =
        EncapsulationKey::new(&ML_KEM_768, lattice).map_err(|_| MeetError::Unknown)?.encapsulate().map_err(unknown)?;
    let mine = EphemeralPrivateKey::generate(&X25519, &SystemRandom::new()).map_err(unknown)?;
    let mine_public = mine.compute_public_key().map_err(unknown)?;
    let theirs = UnparsedPublicKey::new(&X25519, curve);
    let secret = agreement::agree_ephemeral(mine, theirs, MeetError::Unknown, |second| {
        let all = [first.as_ref(), second, mine_public.as_ref(), curve, LABEL].concat();
        Ok(digest::digest(&digest::SHA3_256, &all))
    })?;
    let secret = secret.as_ref().try_into().expect("SHA3-256 is 32 bytes");
    Ok((secret, [wrapped.as_ref(), mine_public.as_ref()].concat()))
}

/// Seals something for the guest with this public half. `room` has to be there on both sides as well, so it can only
/// come from somebody who has the link.
pub fn seal_for(public: &[u8], room: &Key, place: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let (secret, mut sealed) = wrap(public)?;
    debug_assert_eq!(sealed.len(), WRAPPED);
    let key = Key::new(derive(&[&secret, room.bytes().as_ref()], &[b"for one guest"]));
    sealed.extend(key.seal(place, data));
    Ok(sealed)
}
