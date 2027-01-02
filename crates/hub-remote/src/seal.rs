//! What a phone and the hub say to each other is sealed with a key that only the scanned code and the hub have. The address
//! of the page has no certificate, because nobody gives one to a hub at home, so nothing else protects it on its way.
//! `page/way.js` is the other end.
//!
//! It keeps everybody out who only listens in the network at home. Somebody who can change what goes through it, such as a
//! router that was taken over, could change the page itself. So a code is only for one device, and only for what the remote
//! control in the living room can do as well.
//!
//! Both sides begin with 16 random bytes. Each message has a random nonce in front of it and is sealed with
//! ChaCha20-Poly1305, which also covers those bytes, whose message it is and the how manieth. So nobody can change, leave out
//! or repeat one, or say something again in another talk.
//!
//! Browsers keep their own ciphers for pages with a certificate, so the page has one with it, `page/cipher.js`. To make it
//! again: `npm i @noble/ciphers esbuild`, and
//! `echo "export { chacha20poly1305 as cipher } from '@noble/ciphers/chacha.js';" | npx esbuild --bundle --minify
//! --format=esm --target=safari15,chrome100,firefox100`.

use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use hub_primitives::random;
use zeroize::Zeroizing;

pub const HELLO: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Side {
    Hub = 1,
    Phone = 2,
}

/// One end of a talk.
pub struct Seal {
    key: LessSafeKey,
    hellos: Vec<u8>,
    side: Side,
    said: u64,
    heard: u64,
}

/// Sixteen bytes that nobody has said before.
pub fn hello() -> [u8; HELLO] {
    let mut hello = [0; HELLO];
    random(&mut hello);
    hello
}

impl Seal {
    pub fn new(key: &[u8; 32], hub: &[u8; HELLO], phone: &[u8; HELLO], side: Side) -> Self {
        let key = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("the key is 32 bytes"));
        Self { key, hellos: [*hub, *phone].concat(), side, said: 0, heard: 0 }
    }

    fn place(&self, side: Side, number: u64) -> Aad<Vec<u8>> {
        Aad::from([&self.hellos[..], &[side as u8], &number.to_be_bytes()].concat())
    }

    pub fn seal(&mut self, plain: &[u8]) -> Vec<u8> {
        let mut nonce = [0; NONCE_LEN];
        random(&mut nonce);
        let place = self.place(self.side, self.said);
        self.said += 1;
        let mut sealed = plain.to_vec();
        let tag = self.key.seal_in_place_separate_tag(Nonce::assume_unique_for_key(nonce), place, &mut sealed);
        [&nonce[..], &sealed, tag.expect("a message is never too large").as_ref()].concat()
    }

    /// Nothing if it isn't the next message of the other side.
    pub fn open(&mut self, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (nonce, sealed) = sealed.split_first_chunk::<NONCE_LEN>()?;
        let other = if self.side == Side::Hub { Side::Phone } else { Side::Hub };
        let place = self.place(other, self.heard);
        // Typed text can be a password.
        let mut plain = Zeroizing::new(sealed.to_vec());
        let length = self.key.open_in_place(Nonce::assume_unique_for_key(*nonce), place, &mut plain).ok()?.len();
        plain.truncate(length);
        self.heard += 1;
        Some(plain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn both(key: [u8; 32]) -> (Seal, Seal) {
        let (hub, phone) = (hello(), hello());
        (Seal::new(&key, &hub, &phone, Side::Hub), Seal::new(&key, &hub, &phone, Side::Phone))
    }

    #[test]
    fn each_message_fits_only_in_its_place() {
        let (mut hub, mut phone) = both([7; 32]);
        let (first, second) = (phone.seal(b"up"), phone.seal(b"down"));
        assert!(hub.open(&second).is_none(), "one was left out");
        assert_eq!(hub.open(&first).unwrap()[..], *b"up");
        assert!(hub.open(&first).is_none(), "it was said already");
        assert_eq!(hub.open(&second).unwrap()[..], *b"down");
        assert!(phone.open(&second).is_none(), "it is the phone's own");

        let (mut another, _) = both([7; 32]);
        assert!(another.open(&first).is_none(), "it is from another talk");
        let mut changed = first.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(both([7; 32]).0.open(&changed).is_none() && both([7; 32]).0.open(b"short").is_none());
    }
}
