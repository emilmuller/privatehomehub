//! Sound and pictures are sealed on the device that recorded them and opened on those that play them.
//!
//! The key comes from the group of the chat (MLS), so it is as safe from quantum computers as messages are, and
//! somebody who left the chat does not have the next one. The connection underneath is encrypted as well, but nothing
//! depends on that: a hub that passes a call on hears and sees nothing.
//!
//! All members of a chat know the key of a call. One of them could therefore pretend to be another one, but only while
//! also controlling the network between the two. Signal, WhatsApp and SFrame (RFC 9605) accept the same.

use std::{collections::VecDeque, fmt};

use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf::{HKDF_SHA384, Salt},
};
use zeroize::Zeroize;

use crate::{CallError, Result};

/// What the members of a chat know in common for one call, for as long as nobody comes or goes.
#[derive(Clone)]
pub struct CallKey {
    /// Tells keys of the same call apart. The lowest bits of the epoch of the group.
    pub epoch: u8,
    secret: [u8; 32],
}

impl CallKey {
    pub fn new(epoch: u64, secret: [u8; 32]) -> Self {
        Self { epoch: epoch as u8, secret }
    }

    /// One stream of one device has a key that nothing else ever uses, so counting is enough for unique nonces.
    fn of(&self, stream: &Stream) -> LessSafeKey {
        let secret = Salt::new(HKDF_SHA384, b"private home hub, a call, version 1").extract(&self.secret);
        let kind = [stream.kind as u8];
        let info: [&[u8]; 2] = [&stream.part, &kind];
        let okm = secret.expand(&info, &AES_256_GCM).expect("the length of a key is always fine");
        LessSafeKey::new(UnboundKey::from(okm))
    }
}

impl Drop for CallKey {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

impl fmt::Debug for CallKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallKey").field("epoch", &self.epoch).finish_non_exhaustive()
    }
}

/// Somebody's part in a call: a random number, new every time a device joins, also when it joins the same call again.
pub type Part = [u8; 16];

pub fn new_part() -> Part {
    let mut part = Part::default();
    aws_lc_rs::rand::fill(&mut part).expect("the system has random numbers");
    part
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    Voice = 0,
    Camera = 1,
    Screen = 2,
    /// What a shared screen plays.
    ScreenSound = 3,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Voice, Self::Camera, Self::Screen, Self::ScreenSound];

    pub const fn is_sound(self) -> bool {
        matches!(self, Self::Voice | Self::ScreenSound)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stream {
    pub part: Part,
    pub kind: Kind,
}

/// The epoch and the number in front of what is sealed, and the proof behind it.
pub const EXTRA: usize = HEAD + 16;
const HEAD: usize = 5;

fn nonce(number: u32) -> Nonce {
    let mut nonce = [0; NONCE_LEN];
    nonce[NONCE_LEN - 4..].copy_from_slice(&number.to_be_bytes());
    Nonce::assume_unique_for_key(nonce)
}

/// What travels in the open next to a sealed frame, but cannot be changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Label {
    pub time: u32,
    /// How many pictures back the one is that this one builds on. Whoever passes a call on has to know.
    pub back: u8,
}

impl Label {
    fn sealed_with(self, head: &[u8]) -> Aad<[u8; HEAD + 5]> {
        let mut all = [0; HEAD + 5];
        all[..HEAD].copy_from_slice(head);
        all[HEAD..HEAD + 4].copy_from_slice(&self.time.to_be_bytes());
        all[HEAD + 4] = self.back;
        Aad::from(all)
    }
}

pub struct Sealer {
    stream: Stream,
    epoch: u8,
    key: LessSafeKey,
    next: u32,
}

impl Sealer {
    pub fn new(stream: Stream, key: &CallKey) -> Self {
        Self { stream, epoch: key.epoch, key: key.of(&stream), next: 0 }
    }

    /// Somebody came or went, so everything from now on is sealed with another key. Numbers go on, because the other
    /// side puts frames in order by them.
    pub fn renew(&mut self, key: &CallKey) {
        self.epoch = key.epoch;
        self.key = key.of(&self.stream);
    }

    /// The number of the frame, and the frame.
    pub fn seal(&mut self, frame: &[u8], label: Label) -> Result<(u32, Vec<u8>)> {
        let number = self.next;
        // Eight months at 200 frames a second.
        self.next = number.checked_add(1).ok_or(CallError::Sealing)?;
        let mut sealed = Vec::with_capacity(frame.len() + EXTRA);
        sealed.push(self.epoch);
        sealed.extend(number.to_be_bytes());
        let aad = label.sealed_with(&sealed);
        sealed.extend_from_slice(frame);
        let proof = self.key.seal_in_place_separate_tag(nonce(number), aad, &mut sealed[HEAD..]);
        sealed.extend_from_slice(proof.map_err(|_| CallError::Sealing)?.as_ref());
        Ok((number, sealed))
    }
}

/// People rarely come and go faster than keys are forgotten.
const MOST_KEYS: usize = 4;

pub struct Opener {
    stream: Stream,
    /// The newest is last. Earlier ones still open what comes from devices that do not have the newest yet.
    keys: VecDeque<(u8, LessSafeKey)>,
    seen: Seen,
}

impl Opener {
    pub fn new(stream: Stream, key: &CallKey) -> Self {
        Self { stream, keys: [(key.epoch, key.of(&stream))].into(), seen: Seen::default() }
    }

    pub fn renew(&mut self, key: &CallKey) {
        self.keys.push_back((key.epoch, key.of(&self.stream)));
        while self.keys.len() > MOST_KEYS {
            self.keys.pop_front();
        }
    }

    /// Stops opening anything sealed before the last change.
    pub fn forget_old(&mut self) {
        self.keys.drain(..self.keys.len() - 1);
    }

    pub fn open(&mut self, sealed: &[u8], label: Label) -> Result<(u32, Vec<u8>)> {
        let (head, frame) = sealed.split_first_chunk::<HEAD>().ok_or(CallError::Sealing)?;
        let [epoch, number @ ..] = *head;
        let number = u32::from_be_bytes(number);
        let (_, key) = self.keys.iter().rev().find(|(known, _)| *known == epoch).ok_or(CallError::Sealing)?;
        if !self.seen.is_new(number) {
            return Err(CallError::Sealing);
        }
        let mut frame = frame.to_vec();
        let opened = key.open_in_place(nonce(number), label.sealed_with(head), &mut frame);
        let length = opened.map_err(|_| CallError::Sealing)?.len();
        frame.truncate(length);
        self.seen.remember(number);
        Ok((number, frame))
    }
}

/// Which numbers arrived already, so that nobody can play a recording of an earlier moment into the call.
#[derive(Default)]
struct Seen {
    /// One more than the highest so far.
    next: u32,
    /// The last bit is the highest number, the one before it the number before, and so on.
    recent: u128,
}

impl Seen {
    fn is_new(&self, number: u32) -> bool {
        number >= self.next || {
            let back = self.next - 1 - number;
            back < u128::BITS && self.recent & (1 << back) == 0
        }
    }

    fn remember(&mut self, number: u32) {
        if number >= self.next {
            self.recent = self.recent.checked_shl(number - self.next + 1).unwrap_or(0);
            self.next = number + 1;
        }
        self.recent |= 1 << (self.next - 1 - number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABEL: Label = Label { time: 960, back: 1 };

    fn both() -> (Sealer, Opener) {
        let (stream, key) = (Stream { part: new_part(), kind: Kind::Voice }, CallKey::new(4, [9; 32]));
        (Sealer::new(stream, &key), Opener::new(stream, &key))
    }

    #[test]
    fn opens_once_and_only_what_nobody_changed() {
        let (mut sealer, mut opener) = both();
        let (_, sealed) = sealer.seal(b"hello", LABEL).unwrap();
        assert!(opener.open(&sealed, Label { time: 961, ..LABEL }).is_err());
        assert!(opener.open(&sealed, Label { back: 0, ..LABEL }).is_err());
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(opener.open(&changed, LABEL).is_err());
        }
        assert_eq!(opener.open(&sealed, LABEL).unwrap(), (0, b"hello".to_vec()));
        assert!(opener.open(&sealed, LABEL).is_err());
    }

    #[test]
    fn opens_what_comes_in_another_order() {
        let (mut sealer, mut opener) = both();
        let sealed: Vec<_> = (0..300).map(|_| sealer.seal(b"hm", LABEL).unwrap().1).collect();
        for number in [0, 2, 1, 200, 73, 199, 299] {
            assert!(opener.open(&sealed[number], LABEL).is_ok(), "{number}");
            assert!(opener.open(&sealed[number], LABEL).is_err(), "{number}");
        }
        assert!(opener.open(&sealed[150], LABEL).is_err(), "too long ago to know");
    }

    #[test]
    fn a_new_key_shuts_out_the_old_one() {
        let (mut sealer, mut opener) = both();
        let on_the_way = sealer.seal(b"old", LABEL).unwrap().1;
        let late = sealer.seal(b"late", LABEL).unwrap().1;
        let next = CallKey::new(5, [1; 32]);
        sealer.renew(&next);
        let new = sealer.seal(b"new", LABEL).unwrap().1;
        assert!(opener.open(&new, LABEL).is_err());
        opener.renew(&next);
        assert_eq!(opener.open(&new, LABEL).unwrap(), (2, b"new".to_vec()));
        assert!(opener.open(&on_the_way, LABEL).is_ok());
        opener.forget_old();
        assert!(opener.open(&late, LABEL).is_err());
    }
}
